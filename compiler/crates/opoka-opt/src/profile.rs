//! Profiles: how often each block of a program ran, and what follows from that.
//!
//! `count` makes a program write that to a file when `main` returns. `apply` reads the file for the next
//! build of the same program and says which code runs rarely and which way branches usually go. Like
//! every hint, that changes how fast the code is and never what it does.
//!
//! The file has the text `OPPROF1` and a line feed, a number that stands for the functions and their
//! blocks, the number of counts, and the counts, each with 8 bytes, the lowest first.

use crate::flow::ways_in;
use opoka_lir::*;

const START: &[u8; 8] = b"OPPROF1\n";
const HEADER: usize = 24;

/// A number that is another one if the program has other functions or blocks.
fn shape(m: &Module) -> u64 {
    let mut h = blake3::Hasher::new();
    for f in &m.functions {
        h.update(f.name.as_bytes());
        h.update(&(f.blocks.len() as u64).to_le_bytes());
    }
    u64::from_le_bytes(h.finalize().as_bytes()[..8].try_into().expect("eight bytes"))
}

/// Finds a function of C, or declares it.
fn of_c(m: &mut Module, name: &str, params: &[Type], result: Type) -> Func {
    if let Some(i) = m.functions.iter().position(|f| f.name == name) {
        return Func(i as u32);
    }
    let params = params.iter().map(|t| Param::new(*t)).collect();
    let signature = Signature { c: true, params, named: None, results: vec![Param::new(result)], may: Effects::IO };
    m.functions.push(Function { name: name.into(), linkage: Linkage::Import, signature, ..Function::default() });
    Func(m.functions.len() as u32 - 1)
}

/// Makes a program count how often its blocks run, and write that to a file.
pub fn count(m: &mut Module, path: &str) -> Result<(), String> {
    let main = m.functions.iter().position(|f| f.name == "main" && f.is_defined()).ok_or("only a program with `main` can write a profile")?;
    let count: usize = m.functions.iter().map(|f| f.blocks.len()).sum();
    let mut bytes = START.to_vec();
    bytes.extend(shape(m).to_le_bytes());
    bytes.extend((count as u64).to_le_bytes());
    bytes.resize(HEADER + 8 * count, 0);
    let size = bytes.len();
    let mut data = |name: &str, writable, bytes| {
        m.data.push(Data { name: name.into(), linkage: Linkage::Local, writable, align: 8, bytes, ..Data::default() });
        DataId(m.data.len() as u32 - 1)
    };
    let counts = data("profile.counts", true, bytes);
    let file = data("profile.path", false, [path.as_bytes(), &[0]].concat());
    let mut at = HEADER as i32;
    for f in &mut m.functions {
        for b in &mut f.blocks {
            f.values.extend([Type::I64; 2]);
            let n = f.values.len() as u32;
            let (one, old) = (Value(n - 2), Value(n - 1));
            // Threads may be in the same block.
            let add = Op::AtomicUpdate(Update::Add, Address::from(counts).plus(at), one, Order::Relaxed);
            b.insts.splice(0..0, [Inst { results: vec![one], op: Op::Int(Type::I64, 1), at: Loc::default() }, Inst { results: vec![old], op: add, at: Loc::default() }]);
            at += 8;
        }
    }
    let creat = of_c(m, "creat", &[PTR, Type::I32], Type::I32);
    let write = of_c(m, "write", &[Type::I32, PTR, Type::I64], Type::I64);
    let close = of_c(m, "close", &[Type::I32], Type::I32);
    let f = std::mem::take(&mut m.functions[main]);
    let mut b = Builder { f, at: Block(0), loc: Loc::default() };
    for i in 0..b.f.blocks.len() {
        if let End::Return(v) = b.f.blocks[i].end.clone() {
            b.switch_to(Block(i as u32));
            let (path, mode) = (b.address(file), b.int(Type::I32, 0o644));
            let to = b.call(Callee::Known(creat), vec![path, mode], &[Type::I32])[0];
            let (from, n) = (b.address(counts), b.size(size as u64));
            b.call(Callee::Known(write), vec![to, from, n], &[Type::I64]);
            b.call(Callee::Known(close), vec![to], &[Type::I32]);
            b.end(End::Return(v));
        }
    }
    b.f.renumber();
    m.functions[main] = b.f;
    m.functions.iter_mut().for_each(Function::renumber);
    effects::infer(m);
    Ok(())
}

/// How much rarer something is than what it is compared with to be called rare, and how much more often
/// a branch goes one way to be called usual.
const RARE: u64 = 100;
const USUAL: u64 = 8;

/// Uses a profile of the same program.
pub fn apply(m: &mut Module, profile: &[u8]) -> Result<(), String> {
    let number = |i: usize| profile.get(i..i + 8).map(|b| u64::from_le_bytes(b.try_into().expect("eight bytes")));
    if profile.get(..8) != Some(START) {
        return Err("this is no profile".into());
    }
    let count: usize = m.functions.iter().map(|f| f.blocks.len()).sum();
    if number(8) != Some(shape(m)) || number(16) != Some(count as u64) || profile.len() != HEADER + 8 * count {
        return Err("this is the profile of another program, or of another version of it".into());
    }
    let mut at = HEADER;
    for f in m.functions.iter_mut().filter(|f| f.is_defined()) {
        let counts: Vec<u64> = (0..f.blocks.len()).map(|i| number(at + 8 * i).expect("it is there")).collect();
        at += 8 * counts.len();
        f.attributes.cold = counts[0] == 0;
        if counts[0] == 0 {
            continue;
        }
        let ways = ways_in(f);
        for i in 0..f.blocks.len() {
            let b = &mut f.blocks[i];
            b.cold = i > 0 && counts[i].saturating_mul(RARE) < counts[0];
            if let End::Branch(_, yes, no, likely) = &mut b.end {
                let (y, n) = (yes.block.index(), no.block.index());
                // A block with one way into it runs as often as that way is taken.
                let (known_y, known_n) = (ways[y] == 1, ways[n] == 1);
                let to_y = if known_y { counts[y] } else { counts[i].saturating_sub(counts[n]) };
                let to_n = if known_n { counts[n] } else { counts[i].saturating_sub(counts[y]) };
                *likely = match (known_y || known_n) && to_y + to_n > 0 {
                    true if to_y / USUAL >= to_n => Some(true),
                    true if to_n / USUAL >= to_y => Some(false),
                    _ => None,
                };
            }
        }
    }
    Ok(())
}
