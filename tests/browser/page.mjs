// Loads `module.op` as a page would, and calls its functions.
//   node --experimental-wasm-memory64 page.mjs MODULE
import { readFileSync } from "node:fs";

let memory;
const env = {
    shown: (n) => console.log(`shown ${n}`),
    ended: (at, size) => { throw new Error(`ended: ${Buffer.from(memory.buffer, Number(at), Number(size))}`); },
};
const { instance } = await WebAssembly.instantiate(readFileSync(process.argv[2]), { env });
memory = instance.exports.memory;
console.log(Object.keys(instance.exports).join(" "));
for (let i = 0; i < 3; i++) instance.exports.frame(0.5);
try {
    instance.exports.deep(1n);
} catch (e) {
    // Which of the two limits comes first is the host's business: its own, or the end of the stack in the memory.
    console.log(/call stack|out of bounds/.test(e.message) ? "too deep" : e.message);
}
