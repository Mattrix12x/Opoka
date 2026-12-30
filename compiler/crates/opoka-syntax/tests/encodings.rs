//! OP-JSON, OP-Bin and hashes (REP-11..15, REP-19) on every source in the specification and on
//! corrupted input.

mod common;

use opoka_syntax::{canonical, decl, module, parser, print};
use opoka_tree::{bin, field as f, hash, json, Node, Value};
use common::parsing_sources;

fn modules() -> Vec<(String, Node)> {
    parsing_sources().into_iter().map(|(name, text)| (name.clone(), module(&text).unwrap_or_else(|e| panic!("{name}: {e}")))).collect()
}

#[test]
fn json_and_bin_round_trip_every_source() {
    let mut failures = Vec::new();
    for (name, t) in modules() {
        let text = json::encode(&t).unwrap();
        match canonical::decode_json(&text) {
            Ok(back) if back == t => {
                if json::encode(&back).unwrap() != text {
                    failures.push(format!("{name}: OP-JSON is not unique"));
                }
            }
            Ok(back) => failures.push(format!("{name}: OP-JSON changes {}", t.difference(&back).unwrap())),
            Err(e) => failures.push(format!("{name}: OP-JSON does not decode: {e}")),
        }
        let bytes = bin::encode(&t).unwrap();
        match canonical::decode_bin(&bytes) {
            Ok(back) if back == t => {
                if bin::encode(&back).unwrap() != bytes {
                    failures.push(format!("{name}: OP-Bin is not unique"));
                }
            }
            Ok(back) => failures.push(format!("{name}: OP-Bin changes {}", t.difference(&back).unwrap())),
            Err(e) => failures.push(format!("{name}: OP-Bin does not decode: {e}")),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Every declaration's hashes, by DeclPath.
fn hashes(t: &Node) -> Vec<(String, hash::Hash, hash::Hash)> {
    decl::decls("m", t)
        .into_iter()
        .map(|d| (d.path, hash::body_hash(d.node).unwrap(), hash::interface_hash(d.node).unwrap()))
        .collect()
}

#[test]
fn hashes_ignore_comments_and_layout() {
    for (name, text) in parsing_sources() {
        let t = module(&text).unwrap();
        // The same program with every comment removed and every gap a single space.
        let parsed = parser::parse(&text);
        let mut flat = String::new();
        let mut prev = None;
        let mut in_fstring = false;
        for tok in &parsed.tokens {
            let kind = opoka_syntax::generated::TERMINALS[tok.kind as usize];
            if kind == "EOF" {
                break;
            }
            if let Some(e) = prev {
                flat.push_str(if in_fstring { &text[e..tok.start] } else { " " });
            }
            flat.push_str(&text[tok.start..tok.end]);
            in_fstring = match kind {
                "FSTRING_START" => true,
                "FSTRING_END" => false,
                _ => in_fstring,
            };
            prev = Some(tok.end);
        }
        let u = module(&flat).unwrap();
        assert_eq!(hashes(&t), hashes(&u), "{name}");
        assert_eq!(hashes(&t), hashes(&module(&print::print(&t)).unwrap()), "{name}");
    }
}

#[test]
fn a_body_change_keeps_the_interface_hash() {
    let a = module("pub fn f(x: u32) -> u32 {\n    return x;\n}\n").unwrap();
    let b = module("pub fn f(x: u32) -> u32 {\n    return x + 1;\n}\n").unwrap();
    let c = module("pub fn f(x: u64) -> u32 {\n    return x;\n}\n").unwrap();
    let (fa, fb, fc) = (&a.list(f::FILE_ITEMS)[0], &b.list(f::FILE_ITEMS)[0], &c.list(f::FILE_ITEMS)[0]);
    assert_ne!(hash::body_hash(fa), hash::body_hash(fb));
    assert_eq!(hash::interface_hash(fa), hash::interface_hash(fb));
    assert_ne!(hash::interface_hash(fa), hash::interface_hash(fc));
    // Impl members' bodies are not part of the impl's interface; contracts and constants are.
    let i1 = module("impl S {\n    fn g() {\n    }\n}\n").unwrap();
    let i2 = module("impl S {\n    fn g() {\n        h();\n    }\n}\n").unwrap();
    assert_eq!(hash::interface_hash(&i1.list(f::FILE_ITEMS)[0]), hash::interface_hash(&i2.list(f::FILE_ITEMS)[0]));
    let k1 = module("const N: u32 = 1;\n").unwrap();
    let k2 = module("const N: u32 = 2;\n").unwrap();
    assert_ne!(hash::interface_hash(&k1.list(f::FILE_ITEMS)[0]), hash::interface_hash(&k2.list(f::FILE_ITEMS)[0]));
}

#[test]
fn decoders_reject_damaged_input_without_crashing() {
    let t = module(&std::fs::read_to_string(common::repo_root().join("specification/examples/errors.op")).unwrap()).unwrap();
    let bytes = bin::encode(&t).unwrap();
    let text = json::encode(&t).unwrap();
    // Every proper prefix is rejected.
    for n in (0..bytes.len()).step_by(7) {
        assert!(bin::decode(&bytes[..n]).is_err(), "OP-Bin prefix of {n} bytes");
    }
    for n in (0..text.len()).step_by(11).filter(|&n| text.is_char_boundary(n)) {
        assert!(json::decode(&text[..n]).is_err(), "OP-JSON prefix of {n} bytes");
    }
    // Damaged bytes never crash a decoder, and whatever decodes is a valid tree.
    for (k, i) in (0..bytes.len()).step_by(3).enumerate() {
        let mut d = bytes.clone();
        d[i] ^= [0x01, 0x80, 0xff, 0x10][k % 4];
        if let Ok(n) = bin::decode(&d) {
            n.validate().unwrap();
        }
    }
    for i in (0..text.len()).step_by(5) {
        let mut d = text.clone().into_bytes();
        d[i] = b"{}[],:\"x0"[i % 9];
        if let Ok(s) = std::str::from_utf8(&d)
            && let Ok(n) = json::decode(s) {
                n.validate().unwrap();
            }
    }
}

#[test]
fn decoders_reject_what_is_not_canonical() {
    let t = module("use a.b;\n\nfn f() {\n    g(1);\n}\n").unwrap();
    let text = json::encode(&t).unwrap();
    let bytes = bin::encode(&t).unwrap();
    let rejected_json = [
        text.replacen(":", ": ", 1),                                     // whitespace
        text.replacen(r#"{"format":"op-json","version":1,"#, r#"{"version":1,"format":"op-json","#, 1), // member order
        text.replacen(r#""kind":"use","attrs":[],"#, r#""kind":"use","#, 1), // a list left out
        text.replacen(r#""path":["a","b"]"#, r#""path":["a","\u0062"]"#, 1), // an unneeded escape
        text.replacen(r#""kind":"name""#, r#""kind":"nothing""#, 1),    // an unknown kind
        format!("{text} "),                                              // text after the end
    ];
    for bad in &rejected_json {
        assert!(json::decode(bad).is_err(), "accepted: {bad}");
    }
    let mut wrong_magic = bytes.clone();
    wrong_magic[0] = b'X';
    let mut overlong = bytes[..6].to_vec();
    overlong.extend_from_slice(&[0x83, 0x00]); // the length of "0.1" written in two bytes
    overlong.extend_from_slice(&bytes[7..]);
    let mut extra = bytes.clone();
    extra.push(0);
    for bad in [wrong_magic, overlong, extra] {
        assert!(bin::decode(&bad).is_err());
    }
    // Schema-valid trees that printing would change are rejected by the canonical decoders.
    let mut unsorted = t.clone();
    if let Value::List(items) = &mut unsorted.fields[f::FILE_ITEMS] {
        items.reverse();
    }
    let e = canonical::decode_json(&json::encode(&unsorted).unwrap()).unwrap_err();
    assert!(e.contains("not canonical"), "{e}");
    assert!(canonical::decode_bin(&bin::encode(&unsorted).unwrap()).is_err());
    // Error nodes have a JSON form but no binary one (REP-7).
    let broken = parser::parse("fn f( {\n}\n");
    let built = opoka_syntax::tree::build(&broken, "fn f( {\n}\n");
    assert!(json::encode(&built.root).is_ok());
    assert!(bin::encode(&built.root).is_err());
}
