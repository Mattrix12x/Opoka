#!/usr/bin/env node
// E1: token cost of candidate notations for one fixed program.
//
// Deterministic and offline. Reads programs/, writes generated/ (JSON
// encodings derived mechanically from programs/20-op-ast.sexpr) and
// results.json / results.md. Re-running on the same inputs and package
// versions must produce byte-identical outputs.
import { readFileSync, writeFileSync, readdirSync, mkdirSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { encode as encodeO200k } from 'gpt-tokenizer/encoding/o200k_base';
import { encode as encodeCl100k } from 'gpt-tokenizer/encoding/cl100k_base';
import llama3 from 'llama3-tokenizer-js';
import { countTokens as countClaudeLegacy } from '@anthropic-ai/tokenizer';

const here = dirname(fileURLToPath(import.meta.url));
const PROGRAMS = join(here, 'programs');
const GENERATED = join(here, 'generated');

const TOKENIZERS = [
  { id: 'o200k', label: 'o200k_base (OpenAI, GPT-4o family)', pkg: 'gpt-tokenizer',
    count: (s) => encodeO200k(s).length },
  { id: 'cl100k', label: 'cl100k_base (OpenAI, GPT-4)', pkg: 'gpt-tokenizer',
    count: (s) => encodeCl100k(s).length },
  { id: 'llama3', label: 'Llama 3 (Meta)', pkg: 'llama3-tokenizer-js',
    count: (s) => llama3.encode(s, { bos: false, eos: false }).length },
  { id: 'claude_legacy', label: 'Anthropic legacy (pre-Claude 3, applies NFKC)', pkg: '@anthropic-ai/tokenizer',
    count: (s) => countClaudeLegacy(s) },
];

// What each input file is. `layoutIsSyntax` marks notations where stripping
// indentation would change the program, so the stripped figure is not comparable.
const NOTATIONS = {
  '01-rust.rs': { name: 'Rust', kind: 'real', layoutIsSyntax: false },
  '02-c.c': { name: 'C23', kind: 'real', layoutIsSyntax: false },
  '03-zig.zig': { name: 'Zig', kind: 'real', layoutIsSyntax: false },
  '10-op-brace.op': { name: 'AX keyword+braces', kind: 'candidate', layoutIsSyntax: false },
  '11-op-brace-effects.op': { name: 'AX keyword+braces+effects', kind: 'candidate', layoutIsSyntax: false },
  '12-op-indent.op': { name: 'AX indentation', kind: 'candidate', layoutIsSyntax: true },
  '13-op-lisp.op': { name: 'AX Lisp-style', kind: 'candidate', layoutIsSyntax: false },
  '14-op-terse.op': { name: 'AX terse ASCII sigils', kind: 'candidate', layoutIsSyntax: false },
  '15-op-symbolic.op': { name: 'AX Unicode symbolic', kind: 'candidate', layoutIsSyntax: true },
  '20-op-ast.sexpr': { name: 'Explicit AST, S-expression', kind: 'structured', layoutIsSyntax: false },
  '21-op-ast.array.min.json': { name: 'Explicit AST, JSON arrays (minified)', kind: 'structured', layoutIsSyntax: false },
  '22-op-ast.array.pretty.json': { name: 'Explicit AST, JSON arrays (pretty)', kind: 'structured', layoutIsSyntax: false },
  '23-op-ast.object.min.json': { name: 'Explicit AST, JSON objects (minified)', kind: 'structured', layoutIsSyntax: false },
  '24-op-ast.object.pretty.json': { name: 'Explicit AST, JSON objects (pretty)', kind: 'structured', layoutIsSyntax: false },
};

// Each pair writes the same construct with an ASCII spelling and a Unicode one.
const SYMBOL_PAIRS = [
  ['f(a) -> b', 'f(a) → b'],
  ['p => q', 'p ⇒ q'],
  ['a <= b', 'a ≤ b'],
  ['a >= b', 'a ≥ b'],
  ['a != b', 'a ≠ b'],
  ['a * b', 'a × b'],
  ['a - b', 'a − b'],
  ['p and q', 'p ∧ q'],
  ['p or q', 'p ∨ q'],
  ['not p', '¬p'],
  ['v in xs', 'v ∈ xs'],
  ['forall v', '∀ v'],
  ['fn x', 'λ x'],
  ['return x', '↩ x'],
  ['x = 1', 'x ≔ 1'],
  ['x: i64', 'x: ℤ64'],
  ['Vec<T>', 'Vec⟨T⟩'],
];

// ---------------------------------------------------------------------------
// Minimal S-expression reader: lists, integer atoms, symbol atoms. Throws on
// unbalanced input, so it doubles as a balance check for the Lisp-style file.
function parseSexprs(src, file) {
  const top = [];
  const stack = [top];
  let i = 0;
  while (i < src.length) {
    const ch = src[i];
    if (/\s/.test(ch)) { i++; continue; }
    if (ch === '(') { const list = []; stack[stack.length - 1].push(list); stack.push(list); i++; continue; }
    if (ch === ')') {
      if (stack.length === 1) throw new Error(`${file}: unbalanced ')' at offset ${i}`);
      stack.pop(); i++; continue;
    }
    let j = i;
    while (j < src.length && !/[\s()]/.test(src[j])) j++;
    const atom = src.slice(i, j);
    stack[stack.length - 1].push(/^-?\d+$/.test(atom) ? Number(atom) : atom);
    i = j;
  }
  if (stack.length !== 1) throw new Error(`${file}: unbalanced, ${stack.length - 1} list(s) not closed`);
  return top;
}

// Generic object encoding: (head a b) -> {"kind": head, "args": [a, b]}.
// A realistic named-field schema (ESTree style) would be larger, so this is a lower bound.
function toObjectForm(node) {
  if (!Array.isArray(node)) return node;
  const [head, ...rest] = node;
  if (typeof head !== 'string') throw new Error('every AST list must start with a node kind');
  return rest.length ? { kind: head, args: rest.map(toObjectForm) } : { kind: head };
}

function layoutStripped(text) {
  return text.split('\n').map((l) => l.trimStart()).filter((l) => l.length > 0).join('\n');
}

const CLOSERS = new Set([')', ']', '}', '⟩']);
const DELIMS = new Set(['(', ')', '[', ']', '{', '}', '⟨', '⟩']);

// Longest run of closing delimiters: touching (")))") and separated only by whitespace.
function closerRuns(text) {
  let maxAdjacent = 0, adjacent = 0, maxSpaced = 0, spaced = 0;
  for (const ch of text) {
    if (CLOSERS.has(ch)) { adjacent++; spaced++; }
    else if (/\s/.test(ch)) { adjacent = 0; }
    else { adjacent = 0; spaced = 0; }
    if (adjacent > maxAdjacent) maxAdjacent = adjacent;
    if (spaced > maxSpaced) maxSpaced = spaced;
  }
  return { maxAdjacent, maxSpaced };
}

function countAll(text) {
  return Object.fromEntries(TOKENIZERS.map((t) => [t.id, t.count(text)]));
}

function pkgVersion(name) {
  return JSON.parse(readFileSync(join(here, 'node_modules', name, 'package.json'), 'utf8')).version;
}

// ---------------------------------------------------------------------------
// 1. Derive the JSON encodings from the explicit AST.
const astSrc = readFileSync(join(PROGRAMS, '20-op-ast.sexpr'), 'utf8');
const ast = parseSexprs(astSrc, '20-op-ast.sexpr');
parseSexprs(readFileSync(join(PROGRAMS, '13-op-lisp.op'), 'utf8'), '13-op-lisp.op');
mkdirSync(GENERATED, { recursive: true });
const objectForm = ast.map(toObjectForm);
const generated = {
  '21-op-ast.array.min.json': JSON.stringify(ast) + '\n',
  '22-op-ast.array.pretty.json': JSON.stringify(ast, null, 2) + '\n',
  '23-op-ast.object.min.json': JSON.stringify(objectForm) + '\n',
  '24-op-ast.object.pretty.json': JSON.stringify(objectForm, null, 2) + '\n',
};
for (const [file, text] of Object.entries(generated)) writeFileSync(join(GENERATED, file), text);

// 2. Measure every notation.
const inputs = [
  ...readdirSync(PROGRAMS).sort().map((f) => [f, readFileSync(join(PROGRAMS, f), 'utf8')]),
  ...Object.entries(generated),
];
const rows = [];
for (const [file, text] of inputs) {
  const meta = NOTATIONS[file];
  if (!meta) throw new Error(`no metadata for ${file}`);
  const body = text.replace(/\n+$/, '');
  rows.push({
    file,
    ...meta,
    bytes: Buffer.byteLength(body, 'utf8'),
    chars: [...body].length,
    lines: body.split('\n').length,
    nonAsciiChars: [...body].filter((c) => c.codePointAt(0) > 0x7f).length,
    tokens: countAll(body),
    tokensLayoutStripped: countAll(layoutStripped(body)),
    delimiters: [...body].filter((c) => DELIMS.has(c)).length,
    closerRuns: closerRuns(body),
  });
}
const rust = rows.find((r) => r.file === '01-rust.rs');
for (const r of rows) {
  r.ratioVsRust = Object.fromEntries(TOKENIZERS.map((t) => [t.id, +(r.tokens[t.id] / rust.tokens[t.id]).toFixed(3)]));
  r.meanRatioVsRust = +(TOKENIZERS.reduce((s, t) => s + r.tokens[t.id] / rust.tokens[t.id], 0) / TOKENIZERS.length).toFixed(3);
  r.strippedRatioVsRust = +(r.tokensLayoutStripped.o200k / rust.tokensLayoutStripped.o200k).toFixed(3);
}

// 3. Per-symbol costs.
const symbols = SYMBOL_PAIRS.map(([ascii, unicode]) => ({
  ascii, unicode, asciiTokens: countAll(ascii), unicodeTokens: countAll(unicode),
}));
const nfkcChanged = SYMBOL_PAIRS.map(([, u]) => u).filter((u) => u.normalize('NFKC') !== u)
  .map((u) => [u, u.normalize('NFKC')]);

const versions = Object.fromEntries([...new Set(TOKENIZERS.map((t) => t.pkg))].map((p) => [p, pkgVersion(p)]));
const results = { experiment: 'E1 notation token cost', node: process.version, packages: versions,
  tokenizers: TOKENIZERS.map(({ id, label, pkg }) => ({ id, label, pkg })), notations: rows, symbols, nfkcChanged };
writeFileSync(join(here, 'results.json'), JSON.stringify(results, null, 2) + '\n');

// 4. Human-readable report.
const ids = TOKENIZERS.map((t) => t.id);
const md = [];
md.push('# E1 results: token cost of candidate notations', '');
md.push('Generated by `node measure.mjs`. Do not edit by hand.', '');
md.push(`Node ${process.version}; ` + Object.entries(versions).map(([p, v]) => `${p} ${v}`).join('; ') + '.', '');
md.push('## Whole program, as written', '');
md.push(`| Notation | Kind | Bytes | Chars | ${ids.join(' | ')} | Mean ratio vs Rust | Max \`)))\` run | Max spaced closer run |`);
md.push(`|---|---|---:|---:|${ids.map(() => '---:').join('|')}|---:|---:|---:|`);
for (const r of rows) {
  md.push(`| ${r.name} | ${r.kind} | ${r.bytes} | ${r.chars} | ${ids.map((i) => r.tokens[i]).join(' | ')} | ${r.meanRatioVsRust.toFixed(2)} | ${r.closerRuns.maxAdjacent} | ${r.closerRuns.maxSpaced} |`);
}
md.push('', '## Indentation and blank lines removed (o200k)', '');
md.push('Where layout is part of the syntax the stripped text is a different program, so those rows are marked.', '');
md.push('| Notation | o200k as written | o200k stripped | Stripped ratio vs Rust |');
md.push('|---|---:|---:|---:|');
for (const r of rows) {
  const note = r.layoutIsSyntax ? ' (layout is syntax; not comparable)' : '';
  md.push(`| ${r.name}${note} | ${r.tokens.o200k} | ${r.tokensLayoutStripped.o200k} | ${r.strippedRatioVsRust.toFixed(2)} |`);
}
md.push('', '## ASCII spelling vs Unicode spelling of the same construct', '');
md.push(`| ASCII | Unicode | ${ids.map((i) => `${i} ASCII→Unicode`).join(' | ')} |`);
md.push(`|---|---|${ids.map(() => '---:').join('|')}|`);
for (const s of symbols) {
  md.push(`| \`${s.ascii}\` | \`${s.unicode}\` | ${ids.map((i) => `${s.asciiTokens[i]}→${s.unicodeTokens[i]}`).join(' | ')} |`);
}
const sum = (side, id) => symbols.reduce((a, s) => a + s[side][id], 0);
md.push(`| **total** | | ${ids.map((i) => `**${sum('asciiTokens', i)}→${sum('unicodeTokens', i)}**`).join(' | ')} |`);
md.push('', '## Unicode spellings that NFKC normalization rewrites', '');
md.push('NFKC is applied by the legacy Anthropic tokenizer before encoding and by some text pipelines.', '');
for (const [u, n] of nfkcChanged) md.push(`- \`${u}\` becomes \`${n}\``);
md.push('');
writeFileSync(join(here, 'results.md'), md.join('\n'));
console.log(md.join('\n'));
