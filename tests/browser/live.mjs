// Runs the package `live`: texts in Opoka that are checked and run inside of a module, with the stack that a browser has.
//   node --experimental-wasm-memory64 live.mjs MODULE
import { readFileSync } from "node:fs";

let memory;
const text = (at, size) => Buffer.from(memory.buffer, Number(at), Number(size)).toString();
const mine = {
    page_log: (at, size) => console.log(text(at, size)),
    page_end: (what, a, place, b) => { throw new Error(`${text(what, a)} at ${text(place, b)}`); },
    page_grow: (size) => BigInt(memory.grow(Number(size / 65536n))) * 65536n,
};
const module = new WebAssembly.Module(readFileSync(process.argv[2]));
const { exports } = new WebAssembly.Instance(module, { env: new Proxy(mine, { get: (o, name) => o[name] ?? (() => { throw new Error(`${name} is not expected`); }), has: () => true }) });
memory = exports.memory;
try {
    exports.start();
} catch (e) {
    console.log(e.message);
}
