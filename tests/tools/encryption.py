#!/usr/bin/env python3
"""Compares `crypto` with Python's `hashlib` and with OpenSSL, by the package `cryptography`, on random inputs.

    python3 tests/tools/encryption.py --opc PATH [--seed N] [--count N]
"""

import argparse
import hashlib
import hmac
import random
import struct
import subprocess
import tempfile
from pathlib import Path

from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey, Ed25519PublicKey
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey, X25519PublicKey
from cryptography.hazmat.primitives.ciphers.aead import AESGCM, ChaCha20Poly1305
from cryptography.hazmat.primitives.kdf.hkdf import HKDF

Opoka = r"""
use crypto.aes_gcm;
use crypto.chacha20poly1305;
use crypto.ed25519;
use crypto.ed25519.SigningKey;
use crypto.hmac;
use crypto.sha2;
use crypto.sha2.Sha256;
use crypto.sha2.Sha512;
use crypto.sha3;
use crypto.x25519;
use std.io;

fn array[const N: usize](b: Span[u8]) effects [trap] -> [u8; N] {
    var out: [u8; N] = [0; N];
    out.span_mut().copy_from(b);
    return out;
}

fn done(out: &mut Vec[u8], b: Span[u8]) effects [alloc, trap] {
    out.extend_from_span(u32.truncate(b.len()).to_le_bytes().span());
    out.extend_from_span(b);
}

fn main() effects [alloc, io, trap] {
    let all: Vec[u8] = io.read_all() catch _ => trap("no input");
    var rest: Span[u8] = all.span();
    var out: Vec[u8] = Vec.new();
    while not rest.is_empty() {
        let what: u8 = rest[0];
        rest = rest[1..rest.len()];
        var parts: Vec[Span[u8]] = Vec.new();
        for _ in 0..4 {
            let n: usize = usize.from(u32.from_le_bytes(array(rest[0..4])));
            parts.push(rest[4..4 + n]);
            rest = rest[4 + n..rest.len()];
        }
        let (a, b, c, d) = (parts[0], parts[1], parts[2], parts[3]);
        match what {
            0 => {
                // In parts, whose sizes come from the second input
                var h: Sha256 = Sha256.new();
                var i: Sha512 = Sha512.new();
                var left: Span[u8] = a;
                for n in b {
                    let k: usize = left.len().min(usize.from(*n));
                    h.update(left[0..k]);
                    i.update(left[0..k]);
                    left = left[k..left.len()];
                }
                h.update(left);
                i.update(left);
                var all4: Vec[u8] = Vec.from(h.finish());
                all4.extend(i.finish());
                all4.extend(sha2.sha224(a));
                all4.extend(sha2.sha384(a));
                done(&mut out, all4.span());
            }
            1 => {
                var x: Vec[u8] = Vec.from(sha3.sha3_256(a));
                x.extend(sha3.sha3_384(a));
                x.extend(sha3.sha3_512(a));
                var s: Vec[u8] = Vec.filled(b.len(), 0);
                sha3.shake128(a, s.span_mut());
                x.extend(s.clone());
                sha3.shake256(a, s.span_mut());
                x.extend(s);
                done(&mut out, x.span());
            }
            2 => {
                var x: Vec[u8] = Vec.from(hmac.hmac_sha256(a, b));
                x.extend(hmac.hmac_sha512(a, b));
                var k: Vec[u8] = Vec.filled(c.len(), 0);
                hmac.hkdf_sha256(a, b, d, k.span_mut());
                x.extend(k.clone());
                hmac.pbkdf2_sha256(a, b, 1 + u32.truncate(d.len()), k.span_mut());
                x.extend(k);
                done(&mut out, x.span());
            }
            3 => done(&mut out, chacha20poly1305.seal(&array(a), &array(b), c, d).span()),
            4 => {
                let x: Vec[u8] = chacha20poly1305.open(&array(a), &array(b), c, d) catch _ => Vec.from(b"forged");
                done(&mut out, x.span());
            }
            5 => {
                var x: Vec[u8] = Vec.from(x25519.public_key(&array(a)));
                x.extend(x25519.shared_secret(&array(a), &array(b)) orelse [0; 32]);
                done(&mut out, x.span());
            }
            6 => {
                let k: SigningKey = SigningKey.new(&array(a));
                var x: Vec[u8] = Vec.from(k.public);
                x.extend(k.sign(b));
                done(&mut out, x.span());
            }
            7 => {
                let good: bool = ed25519.verify(&array(a), b, &array(c));
                done(&mut out, [u8.from(good)].span());
            }
            8 => done(&mut out, aes_gcm.seal(a, &array(b), c, d).span()),
            _ => {
                let x: Vec[u8] = aes_gcm.open(a, &array(b), c, d) catch _ => Vec.from(b"forged");
                done(&mut out, x.span());
            }
        }
    }
    io.write_all(out.span()) catch _ => trap("no output");
}
"""


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--opc", required=True)
    a.add_argument("--seed", type=int, default=1)
    a.add_argument("--count", type=int, default=400)
    a = a.parse_args()
    r = random.Random(a.seed)
    raw = dict(encoding=serialization.Encoding.Raw, format=serialization.PublicFormat.Raw)

    def some(most=300):
        return r.randbytes(r.choice([0, 1, 16, 55, 56, 63, 64, 65, 111, 112, 127, 128, 129, 135, 136, 137, r.randrange(most)]))

    jobs = []
    for _ in range(a.count):
        data, sizes = some(1000), r.randbytes(5)
        jobs.append((0, (data, sizes, b"", b""), hashlib.sha256(data).digest() + hashlib.sha512(data).digest() + hashlib.sha224(data).digest() + hashlib.sha384(data).digest()))
        n = r.randrange(400)
        jobs.append((1, (data, bytes(n), b"", b""), hashlib.sha3_256(data).digest() + hashlib.sha3_384(data).digest() + hashlib.sha3_512(data).digest() + hashlib.shake_128(data).digest(n) + hashlib.shake_256(data).digest(n)))
        key, text, n, info = some(), some(), 1 + r.randrange(200), some(40)
        want = hmac.digest(key, text, "sha256") + hmac.digest(key, text, "sha512") + HKDF(hashes.SHA256(), n, text, info).derive(key) + hashlib.pbkdf2_hmac("sha256", key, text, 1 + len(info), n)
        jobs.append((2, (key, text, bytes(n), info), want))
        for seal, unseal, new, size in ((3, 4, ChaCha20Poly1305, 32), (8, 9, AESGCM, r.choice([16, 32]))):
            key, nonce, known, text = r.randbytes(size), r.randbytes(12), some(), some(3000)
            sealed = new(key).encrypt(nonce, text, known)
            jobs.append((seal, (key, nonce, known, text), sealed))
            jobs.append((unseal, (key, nonce, known, sealed), text))
            parts = [bytearray(x) for x in (key, nonce, known, sealed)]
            part = r.choice([p for p in parts if p])
            part[r.randrange(len(part))] ^= 1 << r.randrange(8)
            jobs.append((unseal, tuple(map(bytes, parts)), b"forged"))
        mine, theirs = X25519PrivateKey.from_private_bytes(r.randbytes(32)), X25519PublicKey.from_public_bytes(r.randbytes(32))
        secret = mine.private_bytes_raw()
        jobs.append((5, (secret, theirs.public_bytes(**raw), b"", b""), mine.public_key().public_bytes(**raw) + mine.exchange(theirs)))
        seed, text = r.randbytes(32), some()
        key = Ed25519PrivateKey.from_private_bytes(seed)
        public, signature = key.public_key().public_bytes(**raw), key.sign(text)
        jobs.append((6, (seed, text, b"", b""), public + signature))
        jobs.append((7, (public, text, signature, b""), b"\x01"))
        parts = [bytearray(x) for x in (public, text or b"a", signature)]
        part = r.choice(parts)
        part[r.randrange(len(part))] ^= 1 << r.randrange(8)
        parts = [bytes(p) for p in parts]
        try:
            Ed25519PublicKey.from_public_bytes(parts[0]).verify(parts[2], parts[1])
            good = b"\x01"
        except InvalidSignature:
            good = b"\x00"
        jobs.append((7, (*parts, b""), good))
        # The number in a signature has only one form.
        s = int.from_bytes(signature[32:], "little") + 2**252 + 27742317777372353535851937790883648493
        jobs.append((7, (public, text, signature[:32] + s.to_bytes(32, "little"), b""), b"\x00"))
    text = b"".join(bytes([w]) + b"".join(struct.pack("<I", len(p)) + p for p in parts) for w, parts, _ in jobs)
    with tempfile.TemporaryDirectory() as d:
        d = Path(d)
        (d / "c.op").write_text(Opoka, encoding="utf-8")
        subprocess.run([a.opc, "build", "--release", "-o", d / "c", d / "c.op"], check=True)
        done = subprocess.run([d / "c"], input=text, capture_output=True)
        if done.returncode:
            raise SystemExit(done.stderr.decode())
    out, at, wrong = done.stdout, 0, {}
    for what, parts, want in jobs:
        n = struct.unpack("<I", out[at:at + 4])[0]
        got = out[at + 4:at + 4 + n]
        at += 4 + n
        if got != want:
            wrong[what] = wrong.get(what, 0) + 1
    print(f"{len(jobs)} results, wrong by kind: {wrong or 'none'}")
    raise SystemExit(bool(wrong))


main()
