// Runs the package `memory` without a browser: the same calls that `web/host.js` makes.
//   node --experimental-wasm-memory64 memory.mjs MODULE HOST.js
import { readFileSync } from "node:fs";

const source = readFileSync(process.argv[3], "utf8");
const module = new WebAssembly.Module(readFileSync(process.argv[2]));
for (const { name } of WebAssembly.Module.imports(module)) if (!source.includes(` ${name}: (`)) console.log(`host.js has no ${name}`);
const KEYS = eval(source.match(/const KEYS = (\[[^\]]*\]);/)[1]);
let memory;
const kept = new Map(), bytes = (at, size) => Buffer.from(memory.buffer, Number(at), Number(size)), text = (at, size) => bytes(at, size).toString();
const mine = {
    page_log: (at, size) => console.log(text(at, size)),
    page_end: (what, a, place, b) => { throw new Error(`${text(what, a)} at ${text(place, b)}`); },
    // Node 22 counts pages with plain numbers here, and browsers with BigInt.
    page_grow: (size) => BigInt(memory.grow(Number(size / 65536n))) * 65536n,
    page_save: (name, a, at, b) => { kept.set(text(name, a), Buffer.from(bytes(at, b))); return 1; },
    page_saved: (name, a) => BigInt(kept.get(text(name, a))?.length ?? -1),
    page_load: (name, a, at, b) => { kept.get(text(name, a)).copy(bytes(at, b)); },
};
const { exports } = new WebAssembly.Instance(module, { env: new Proxy(mine, { get: (o, name) => o[name] ?? (() => { throw new Error(`${name} is not expected`); }), has: () => true }) });
memory = exports.memory;
const frame = (...events) => {
    for (const e of events) exports.page_event(...e);
    exports.frame(0.25);
    exports.page_done();
};
try {
    exports.start();
    console.log(memory.buffer.byteLength < 64 << 20 ? "memory is used again" : `${memory.buffer.byteLength} bytes`);
    const space = KEYS.indexOf("Space");
    frame([0, space, 1, 0], [1, 0, 30, 40], [2, 0, 5, 0], [2, 0, 6, 0]);
    frame([0, space, 0, 0], [0, KEYS.length - 1, 1, 0], [0, 4000000000, 1, 0], [4, 99, 1, 0]);
    // "ż", what is no character, and one more; then a key that is held.
    frame([5, 0x17c, 0, 0], [5, 0xd800, 0, 0], [5, 0x1f40d, 0, 0]);
    frame([0, space, 1, 0], [6, space, 0, 0], [6, 4000000000, 0, 0]);
} catch (e) {
    console.log(e.message);
}
