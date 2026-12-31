// Runs a test as a page would: it loads the module, gives it its functions, and calls its start.
//   node --experimental-wasm-memory64 host.mjs PROGRAM
import { readFileSync, writeSync } from "node:fs";

class Leave { constructor(status) { this.status = status; } }
const text = [];
const env = {
    put: (byte) => { text.push(byte); },
    leave: (status) => { throw new Leave(status); },
};
let status = 101;
try {
    const { instance } = await WebAssembly.instantiate(readFileSync(process.argv[2]), { env });
    instance.exports._start();
} catch (e) {
    if (e instanceof Leave) status = e.status;
    else text.push(...Buffer.from(`the host stops it: ${e.message}\n`));
}
writeSync(1, Buffer.from(text));
process.exit(status);
