//! Makes a program test the facts that its LIR states, while it runs. An optimiser believes facts, so
//! one that does not hold makes wrong code without a sign. A program with these tests says which fact
//! is wrong, and stops.
//!
//! Tested are ranges, alignments, pointers that are not null, that the bytes behind a pointer can be
//! read, and that what is only read, and reached in no other way, is the same when the function ends.

use crate::*;

/// How many bytes behind a pointer are compared at the end of a function.
const COMPARED: u64 = 64;

/// Adds the tests to every function. A test that fails writes a text to standard error with the
/// function `write` of C, and ends the program.
pub fn test_facts(m: &mut Module) {
    let write = match m.functions.iter().position(|f| f.name == "write") {
        Some(i) => Func(i as u32),
        None => {
            let signature = Signature { c: true, named: None, params: vec![Param::new(Type::I32), Param::new(PTR), Param::new(Type::I64)], results: vec![Param::new(Type::I64)], may: Effects::IO };
            m.functions.push(Function { name: "write".into(), linkage: Linkage::Import, signature, ..Function::default() });
            Func(m.functions.len() as u32 - 1)
        }
    };
    let signatures: Vec<Signature> = m.functions.iter().map(|f| f.signature.clone()).collect();
    for i in 0..m.functions.len() {
        if m.functions[i].is_defined() {
            let f = std::mem::take(&mut m.functions[i]);
            let mut t = Tests { m, write, signatures: &signatures, function: format!("`{}`", if f.shown.is_empty() { &f.name } else { &f.shown }) };
            let done = t.function(f);
            m.functions[i] = done;
        }
    }
    // The tests look at memory in a way that counts as an effect.
    effects::infer(m);
}

struct Tests<'m> {
    m: &'m mut Module,
    write: Func,
    signatures: &'m [Signature],
    function: String,
}

/// What was behind a pointer when the function started.
struct Before {
    param: usize,
    pointer: Value,
    bytes: u64,
    slot: Slot,
}

impl Tests<'_> {
    /// The function again, block by block, with tests in it.
    fn function(&mut self, f: Function) -> Function {
        let old = f.blocks.clone();
        let mut b = Builder { f: Function { blocks: old.iter().map(|x| BlockData { insts: Vec::new(), end: End::Unreachable, ..x.clone() }).collect(), ..f }, at: Block(0), loc: Loc::default() };
        let mut before = Vec::new();
        let params: Vec<(Value, Param)> = b.params(Block(0)).to_vec().into_iter().zip(b.f.signature.params.clone()).collect();
        for (i, (v, p)) in params.iter().enumerate() {
            self.value(&mut b, *v, &p.facts, &format!("parameter {i} of {}", self.function.clone()));
            let same = p.facts.no_alias && p.facts.read_only && p.facts.bytes > 0;
            if same {
                let bytes = p.facts.bytes.min(COMPARED);
                let slot = b.slot(bytes, 1);
                self.each_byte(&mut b, *v, bytes, &mut |b, at, byte| b.store(byte, Address::from(slot).plus(at), Access::aligned(1)));
                before.push(Before { param: i, pointer: *v, bytes, slot });
            }
        }
        // Where the first block goes on after its tests.
        let mut start = Some(b.at);
        for (i, block) in old.into_iter().enumerate() {
            b.switch_to(start.take().unwrap_or(Block(i as u32)));
            for inst in block.insts {
                b.loc = inst.at;
                let facts: Vec<Facts> = match &inst.op {
                    Op::Load(_, _, a) => vec![Facts { range: a.range, ..Facts::default() }],
                    Op::Call(Callee::Known(g), _) => self.signatures[g.index()].results.iter().map(|r| r.facts).collect(),
                    Op::Call(Callee::Pointer(_, s), _) => s.results.iter().map(|r| r.facts).collect(),
                    _ => Vec::new(),
                };
                let what = match &inst.op {
                    Op::Call(Callee::Known(g), _) => format!("the result of `{}` in {}", self.m.functions[g.index()].shown, self.function),
                    Op::Call(..) => format!("the result of a call in {}", self.function),
                    _ => format!("what is loaded in {}", self.function),
                };
                let results = inst.results.clone();
                b.f.blocks[b.at.index()].insts.push(inst);
                for (v, f) in results.into_iter().zip(facts) {
                    self.value(&mut b, v, &f, &what);
                }
            }
            b.loc = block.at;
            if let End::Return(_) = block.end {
                for x in &before {
                    let what = format!("something has changed behind parameter {} of {}, which is only read", x.param, self.function);
                    let bad = self.failure(&mut b, &what);
                    self.each_byte(&mut b, x.pointer, x.bytes, &mut |b, at, now| {
                        let was = b.load(Type::I8, Address::from(x.slot).plus(at), Access::aligned(1));
                        let same = b.compare(Compare::Equal, was, now);
                        let next = b.block();
                        b.branch(same, next, bad, None);
                        b.switch_to(next);
                    });
                }
            }
            b.end(block.end);
        }
        b.f.renumber();
        b.f
    }

    fn each_byte(&mut self, b: &mut Builder, p: Value, bytes: u64, f: &mut dyn FnMut(&mut Builder, i32, Value)) {
        for at in 0..bytes as i32 {
            let byte = b.load(Type::I8, Address::from(p).plus(at), Access { volatile: true, ..Access::aligned(1) });
            f(b, at, byte);
        }
    }

    /// Tests the facts about a value where the builder stands.
    fn value(&mut self, b: &mut Builder, v: Value, f: &Facts, what: &str) {
        if let Some((low, high)) = f.range {
            // One comparison for both ends: what is below the range wraps around.
            let from = b.binary_with(Binary::Sub, v, low as i128);
            let fits = b.compare_with(Compare::LessEqualUnsigned, from, high.wrapping_sub(low) as i128);
            self.hold(b, fits, &format!("{what} is outside of its range {low}..{high}"));
        }
        if f.non_null {
            let is = b.compare_with(Compare::NotEqual, v, 0);
            self.hold(b, is, &format!("{what} is null"));
        }
        if f.align > 1 {
            let n = b.convert(Convert::PtrToInt, v, Type::I64);
            let rest = b.binary_with(Binary::And, n, f.align as i128 - 1);
            let fits = b.compare_with(Compare::Equal, rest, 0);
            self.hold(b, fits, &format!("{what} is not aligned to {}", f.align));
        }
        if f.bytes > 0 {
            // The system ends the program if they cannot be read.
            for at in [0, f.bytes - 1] {
                b.load(Type::I8, Address::from(v).plus(at as i32), Access { volatile: true, ..Access::aligned(1) });
            }
        }
    }
    fn hold(&mut self, b: &mut Builder, holds: Value, what: &str) {
        let (bad, next) = (self.failure(b, what), b.block());
        b.branch(holds, next, bad, None);
        b.switch_to(next);
    }
    /// A block that says what is wrong.
    fn failure(&mut self, b: &mut Builder, what: &str) -> Block {
        let (back, bad) = (b.at, b.cold_block());
        b.switch_to(bad);
        let text = format!("a fact is wrong: {what}\n");
        let name = format!("fact.{}", self.m.data.len());
        self.m.data.push(Data { name, linkage: Linkage::Local, writable: false, align: 1, bytes: text.clone().into_bytes(), ..Data::default() });
        let (to, text, n) = (b.int(Type::I32, 2), b.address(DataId(self.m.data.len() as u32 - 1)), b.size(text.len() as u64));
        let types: Vec<Type> = self.signatures.get(self.write.index()).map_or(vec![Type::I64], |s| s.results.iter().map(|r| r.ty).collect());
        b.call(Callee::Known(self.write), vec![to, text, n], &types);
        b.end(End::Trap);
        b.switch_to(back);
        bad
    }
}
