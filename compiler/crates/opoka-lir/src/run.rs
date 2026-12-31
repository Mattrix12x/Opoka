//! Runs LIR as `docs/IR.md` defines it, and notices when a program is undefined: an access that reaches
//! no memory, or none that has been written, or is not aligned, a fact that does not hold,
//! `unreachable`. It is slow, and it is what
//! optimisations are compared with: a program has to do the same before and after.
//!
//! Every area of memory has addresses of its own that are never used again, with space between them.
//! What is not checked: `noalias`, and data races, since there is one thread.

use crate::fold::{evaluate, mask, Bits};
use crate::*;
use std::collections::BTreeMap;

/// Why a program does not go on.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Stop {
    Trap,
    /// A function outside has ended the program.
    Ended(i32),
    /// What is undefined, and where.
    Undefined(String),
    /// It took more steps or calls than it may.
    TooLong,
    /// Something that this interpreter does not do.
    Unsupported(String),
}

type Answer<T> = Result<T, Stop>;

/// The functions that a module imports.
pub trait Outside {
    fn call(&mut self, name: &str, args: &[Bits], memory: &mut Memory) -> Answer<Vec<Bits>>;
}

struct Area {
    bytes: Vec<u8>,
    /// Which of them something has stored to.
    written: Vec<bool>,
    writable: bool,
}

pub struct Memory {
    areas: BTreeMap<u64, Area>,
    next: u64,
    /// What is in memory that nothing has stored to.
    pub unknown: u8,
}

impl Default for Memory {
    fn default() -> Memory {
        Memory { areas: BTreeMap::new(), next: 1 << 32, unknown: 0xA5 }
    }
}

impl Memory {
    pub fn allocate(&mut self, size: u64, align: u64) -> u64 {
        // The address is a multiple of the alignment, and of nothing more, so that code which needs more
        // is noticed.
        let at = self.next.next_multiple_of(2 * align.max(1)) + align.max(1);
        self.next = at + size + 64;
        self.areas.insert(at, Area { bytes: vec![self.unknown; size as usize], written: vec![false; size as usize], writable: true });
        at
    }
    pub fn free(&mut self, at: u64) -> Result<(), String> {
        self.areas.remove(&at).map(|_| ()).ok_or_else(|| format!("{at:#x} is no memory that could be freed"))
    }
    /// How many bytes were asked for at this address.
    pub fn size(&self, at: u64) -> Result<u64, String> {
        self.areas.get(&at).map(|a| a.bytes.len() as u64).ok_or_else(|| format!("no memory begins at {at:#x}"))
    }
    fn find(&self, at: u64, size: u64) -> Result<(u64, usize), String> {
        match self.areas.range(..=at).next_back() {
            Some((base, a)) if at - base + size <= a.bytes.len() as u64 => Ok((*base, (at - base) as usize)),
            _ => Err(format!("{size} bytes at {at:#x} are not in memory")),
        }
    }
    pub fn read(&self, at: u64, size: u64) -> Result<&[u8], String> {
        if size == 0 {
            return Ok(&[]);
        }
        let (base, k) = self.find(at, size)?;
        Ok(&self.areas[&base].bytes[k..k + size as usize])
    }
    pub fn write(&mut self, at: u64, bytes: &[u8]) -> Result<(), String> {
        if bytes.is_empty() {
            return Ok(());
        }
        let (base, k) = self.find(at, bytes.len() as u64)?;
        let a = self.areas.get_mut(&base).expect("just found");
        if !a.writable {
            return Err(format!("{at:#x} belongs to data that does not change"));
        }
        a.bytes[k..k + bytes.len()].copy_from_slice(bytes);
        a.written[k..k + bytes.len()].fill(true);
        Ok(())
    }
    /// Copies bytes. What nothing has written stays so.
    pub fn copy(&mut self, to: u64, from: u64, size: u64) -> Result<(), String> {
        if size == 0 {
            return Ok(());
        }
        let (base, k) = self.find(from, size)?;
        let (a, n) = (&self.areas[&base], size as usize);
        let (bytes, written) = (a.bytes[k..k + n].to_vec(), a.written[k..k + n].to_vec());
        self.write(to, &bytes)?;
        let (base, k) = self.find(to, size)?;
        self.areas.get_mut(&base).expect("just found").written[k..k + n].copy_from_slice(&written);
        Ok(())
    }
    /// A number from memory that something has written.
    pub fn known(&self, at: u64, size: u32) -> Result<Bits, String> {
        let (base, k) = self.find(at, size as u64)?;
        if self.areas[&base].written[k..k + size as usize].contains(&false) {
            return Err(format!("nothing has written all of the {size} bytes at {at:#x}"));
        }
        self.number(at, size)
    }
    pub fn number(&self, at: u64, size: u32) -> Result<Bits, String> {
        let mut out = [0; 16];
        out[..size as usize].copy_from_slice(self.read(at, size as u64)?);
        Ok(Bits::from_le_bytes(out))
    }
    pub fn set(&mut self, at: u64, size: u32, v: Bits) -> Result<(), String> {
        self.write(at, &v.to_le_bytes()[..size as usize])
    }
}

struct Frame {
    f: Func,
    block: usize,
    inst: usize,
    values: Vec<Bits>,
    slots: Vec<u64>,
}

pub struct Machine<'m, 'o> {
    m: &'m Module,
    pub memory: Memory,
    data: Vec<u64>,
    outside: &'o mut dyn Outside,
    /// How many instructions it may still run.
    pub steps: u64,
    /// The `volatile` accesses in their order: whether it writes, the bytes, and the value.
    pub seen: Vec<(bool, u32, Bits)>,
}

/// The most calls that can be open at one time.
const DEPTH: usize = 20_000;

fn address_of(f: Func) -> Bits {
    0x100_0000 + 16 * f.0 as Bits
}

impl<'m, 'o> Machine<'m, 'o> {
    pub fn new(m: &'m Module, outside: &'o mut dyn Outside) -> Machine<'m, 'o> {
        let mut memory = Memory::default();
        let data: Vec<u64> = m.data.iter().map(|d| memory.allocate(d.bytes.len() as u64, d.align as u64)).collect();
        for (d, at) in m.data.iter().zip(&data) {
            memory.write(*at, &d.bytes).expect("its own memory");
            for (offset, s) in &d.addresses {
                let to = match s {
                    Symbol::Func(f) => address_of(*f),
                    Symbol::Data(d, by) => (data[d.index()] as i64 + *by as i64) as Bits,
                };
                memory.set(at + *offset as u64, 8, to).expect("its own memory");
            }
            memory.areas.get_mut(at).expect("just made").writable = d.writable;
        }
        Machine { m, memory, data, outside, steps: 1 << 32, seen: Vec::new() }
    }

    /// Calls a function, and gives its results.
    pub fn call(&mut self, f: Func, args: &[Bits]) -> Answer<Vec<Bits>> {
        let mut frames = Vec::new();
        if let Some(done) = self.enter(&mut frames, f, args.to_vec(), &self.m.functions[f.index()].signature)? {
            return Ok(done);
        }
        loop {
            let frame = frames.last_mut().expect("a function runs");
            let function = &self.m.functions[frame.f.index()];
            let block = &function.blocks[frame.block];
            if self.steps == 0 {
                return Err(Stop::TooLong);
            }
            self.steps -= 1;
            let Some(inst) = block.insts.get(frame.inst) else {
                let at = |what: String| Stop::Undefined(format!("{what}, in `{}` at {}:{}", function.name, block.at.line, block.at.column));
                match &block.end {
                    End::Jump(t) => go(function, frame, t),
                    End::Branch(c, a, b, _) => {
                        let t = if frame.values[c.index()] != 0 { a } else { b };
                        go(function, frame, t);
                    }
                    End::Switch(v, cases, other) => {
                        let v = frame.values[v.index()];
                        go(function, frame, cases.iter().find(|c| c.0 == v).map_or(other, |c| &c.1));
                    }
                    End::Trap => return Err(Stop::Trap),
                    End::Unreachable => return Err(at("`unreachable` is reached".into())),
                    End::Return(values) => {
                        let results: Vec<Bits> = values.iter().map(|v| frame.values[v.index()]).collect();
                        for (v, p) in results.iter().zip(&function.signature.results) {
                            self.holds(p, *v).map_err(|e| at(format!("a result: {e}")))?;
                        }
                        if function.attributes.never_returns {
                            return Err(at("a function that never returns does".into()));
                        }
                        for s in &frame.slots {
                            self.memory.free(*s).expect("its own memory");
                        }
                        frames.pop();
                        let Some(caller) = frames.last_mut() else { return Ok(results) };
                        give(self.m, caller, results);
                    }
                }
                continue;
            };
            let here = |what: String| Stop::Undefined(format!("{what}, in `{}` at {}:{}", function.name, inst.at.line, inst.at.column));
            let value = |v: &Value| frame.values[v.index()];
            let base = |a: &Address| (match a.base {
                Base::Value(v) => value(&v) as u64,
                Base::Slot(s) => frame.slots[s.index()],
                Base::Data(d) => self.data[d.index()],
            }).wrapping_add(a.offset as i64 as u64);
            if let Op::Call(callee, args) = &inst.op {
                let args: Vec<Bits> = args.iter().map(value).collect();
                let (f, s) = match callee {
                    Callee::Known(f) => (*f, &self.m.functions[f.index()].signature),
                    Callee::Pointer(p, s) => {
                        let at = value(p);
                        let f = at.checked_sub(address_of(Func(0))).filter(|k| k % 16 == 0 && k / 16 < self.m.functions.len() as Bits);
                        (Func((f.ok_or_else(|| here(format!("{at:#x} is no function")))? / 16) as u32), &**s)
                    }
                };
                let of = &self.m.functions[f.index()].signature;
                let named = |s: &Signature| s.named.and_then(|n| s.params.get(..n as usize)).map(|p| Signature { params: p.to_vec(), ..s.clone() });
                let same = s.fits(of) || named(s).is_some_and(|a| named(of).is_some_and(|b| a.fits(&b)));
                if !same {
                    return Err(here(format!("`{}` is called as if it had other types", self.m.functions[f.index()].name)));
                }
                if let Some(results) = self.enter(&mut frames, f, args, s).map_err(|e| if let Stop::Undefined(e) = e { here(e) } else { e })? {
                    give(self.m, frames.last_mut().expect("the caller"), results);
                }
                continue;
            }
            let mut out: [Bits; 2] = [0; 2];
            let wrong = |e: String| here(e);
            match &inst.op {
                Op::Func(f) => out[0] = address_of(*f),
                Op::Address(a) => out[0] = base(a) as Bits,
                Op::Load(ty, a, access) => {
                    let at = base(a);
                    aligned(at, access.align).map_err(wrong)?;
                    let n = small(*ty)?;
                    out[0] = if access.written { self.memory.known(at, n) } else { self.memory.number(at, n) }.map_err(wrong)?;
                    if let Some((x, y)) = access.range
                        && !(x..=y).contains(&out[0]) {
                            return Err(here(format!("a load gives {}, which is not from {x} to {y}", out[0])));
                        }
                    if access.volatile {
                        self.seen.push((false, ty.size(), out[0]));
                    }
                }
                Op::Store(v, a, access) => {
                    let (at, ty) = (base(a), function.ty(*v));
                    aligned(at, access.align).map_err(wrong)?;
                    let v = value(v);
                    self.memory.set(at, small(ty)?, v).map_err(wrong)?;
                    if access.volatile {
                        self.seen.push((true, ty.size(), v));
                    }
                }
                Op::Copy { to, from, bytes, align, overlap } => {
                    let (to, from, n) = (value(to) as u64, value(from) as u64, value(bytes) as u64);
                    aligned(to, *align).and_then(|_| aligned(from, *align)).map_err(wrong)?;
                    if !overlap && n > 0 && to < from.saturating_add(n) && from < to.saturating_add(n) {
                        return Err(here("`copy` has ranges that overlap".into()));
                    }
                    self.memory.copy(to, from, n).map_err(wrong)?;
                }
                Op::Fill { to, byte, bytes, align } => {
                    let (to, n) = (value(to) as u64, value(bytes) as u64);
                    aligned(to, *align).map_err(wrong)?;
                    if n > 0 {
                        self.memory.find(to, n).map_err(wrong)?;
                    }
                    self.memory.write(to, &vec![value(byte) as u8; n as usize]).map_err(wrong)?;
                }
                Op::AtomicLoad(ty, a, _) => {
                    let at = base(a);
                    aligned(at, ty.size()).map_err(wrong)?;
                    out[0] = self.memory.known(at, ty.size()).map_err(wrong)?;
                }
                Op::AtomicStore(v, a, _) => {
                    let (at, ty) = (base(a), function.ty(*v));
                    aligned(at, ty.size()).map_err(wrong)?;
                    self.memory.set(at, ty.size(), value(v)).map_err(wrong)?;
                }
                Op::AtomicUpdate(how, a, v, _) => {
                    let (at, ty, v) = (base(a), function.ty(*v), value(v));
                    aligned(at, ty.size()).map_err(wrong)?;
                    let old = self.memory.known(at, ty.size()).map_err(wrong)?;
                    let op = match how {
                        Update::Swap => None,
                        Update::Add => Some(Binary::Add),
                        Update::Sub => Some(Binary::Sub),
                        Update::And => Some(Binary::And),
                        Update::Or => Some(Binary::Or),
                        Update::Xor => Some(Binary::Xor),
                        Update::MinSigned => Some(Binary::MinSigned),
                        Update::MinUnsigned => Some(Binary::MinUnsigned),
                        Update::MaxSigned => Some(Binary::MaxSigned),
                        Update::MaxUnsigned => Some(Binary::MaxUnsigned),
                    };
                    let new = op.map_or(v, |op| fold::binary(op, ty, old, v).expect("it is always defined"));
                    self.memory.set(at, ty.size(), new).map_err(wrong)?;
                    out[0] = old;
                }
                Op::AtomicExchange(a, expected, new, ..) => {
                    let (at, ty) = (base(a), function.ty(*new));
                    aligned(at, ty.size()).map_err(wrong)?;
                    out[0] = self.memory.known(at, ty.size()).map_err(wrong)?;
                    if out[0] == value(expected) {
                        let new = value(new);
                        self.memory.set(at, ty.size(), new).map_err(wrong)?;
                    }
                }
                Op::Fence(..) | Op::Pause => {}
                Op::Asm(_) => return Err(Stop::Unsupported("inline assembly".into())),
                op => {
                    if let Some(t) = inst.results.iter().map(|r| function.ty(*r)).find(|t| t.size() > 16) {
                        return Err(Stop::Unsupported(format!("a value of type {t}")));
                    }
                    let (a, b) = evaluate(op, |v| function.ty(v), |v| Some(value(&v))).ok_or_else(|| here("a division by zero, or whose result does not fit".into()))?;
                    out = [a, b.unwrap_or(0)];
                }
            }
            for (r, v) in inst.results.iter().zip(out) {
                frame.values[r.index()] = v;
            }
            frame.inst += 1;
        }
    }

    /// Starts a function, or calls it if it is outside, which gives its results.
    fn enter(&mut self, frames: &mut Vec<Frame>, f: Func, args: Vec<Bits>, s: &Signature) -> Answer<Option<Vec<Bits>>> {
        let function = &self.m.functions[f.index()];
        for (i, v) in args.iter().enumerate() {
            // What a function of C takes beyond what it names is only in the signature of the call.
            for p in [s.params.get(i), function.signature.params.get(i)].into_iter().flatten() {
                self.holds(p, *v).map_err(|e| Stop::Undefined(format!("the argument {i} of `{}`: {e}", function.name)))?;
            }
        }
        if !function.is_defined() {
            return self.outside.call(&function.name, &args, &mut self.memory).map(Some);
        }
        if frames.len() >= DEPTH {
            return Err(Stop::TooLong);
        }
        let mut slots: Vec<u64> = function.slots.iter().map(|s| self.memory.allocate(s.size as u64, s.align as u64)).collect();
        let mut values = vec![0; function.values.len()];
        for ((p, x), mut v) in function.blocks[0].params.iter().zip(&function.signature.params).zip(args) {
            if x.facts.passing == Passing::Copy {
                // The copy goes away with the slots.
                let own = self.memory.allocate(x.facts.bytes, x.facts.align as u64);
                self.memory.copy(own, v as u64, x.facts.bytes).map_err(|e| Stop::Undefined(format!("an argument of `{}`: {e}", function.name)))?;
                slots.push(own);
                v = own as Bits;
            }
            values[p.index()] = v;
        }
        frames.push(Frame { f, block: 0, inst: 0, values, slots });
        Ok(None)
    }

    /// Whether what is said about a value is true.
    fn holds(&self, p: &Param, v: Bits) -> Result<(), String> {
        let x = &p.facts;
        if x.non_null && v == 0 {
            return Err("it is null".into());
        }
        if x.align > 1 && !v.is_multiple_of(x.align as Bits) {
            return Err(format!("{v:#x} is not aligned to {}", x.align));
        }
        if let Some((a, b)) = x.range
            && !(a..=b).contains(&v) {
                return Err(format!("{v} is not from {a} to {b}"));
            }
        self.memory.read(v as u64, x.bytes).map(|_| ())
    }
}

fn small(ty: Type) -> Answer<u32> {
    if ty.size() <= 16 { Ok(ty.size()) } else { Err(Stop::Unsupported(format!("a value of type {ty}"))) }
}

fn aligned(at: u64, align: u32) -> Result<(), String> {
    if at.is_multiple_of(align as u64) { Ok(()) } else { Err(format!("{at:#x} is not aligned to {align}")) }
}

/// Goes to a block with the values for its parameters.
fn go(f: &Function, frame: &mut Frame, t: &Target) {
    let given: Vec<Bits> = t.args.iter().map(|v| frame.values[v.index()]).collect();
    for (p, v) in f.blocks[t.block.index()].params.iter().zip(given) {
        frame.values[p.index()] = v;
    }
    (frame.block, frame.inst) = (t.block.index(), 0);
}

/// Gives a caller the results of its call, and goes on behind it.
fn give(m: &Module, caller: &mut Frame, results: Vec<Bits>) {
    let inst = &m.functions[caller.f.index()].blocks[caller.block].insts[caller.inst];
    for (r, v) in inst.results.iter().zip(results) {
        caller.values[r.index()] = v;
    }
    caller.inst += 1;
}

/// The functions of C that Opoka's library calls. What a program writes is collected.
#[derive(Default)]
pub struct C {
    pub output: Vec<(i32, Vec<u8>)>,
    /// How many allocations have not been freed.
    pub open: i64,
}

impl Outside for C {
    fn call(&mut self, name: &str, args: &[Bits], memory: &mut Memory) -> Answer<Vec<Bits>> {
        let wrong = |e: String| Stop::Undefined(format!("`{name}`: {e}"));
        Ok(match name {
            "write" => {
                let bytes = memory.read(args[1] as u64, args[2] as u64).map_err(wrong)?.to_vec();
                match self.output.last_mut() {
                    Some((to, all)) if *to == args[0] as i32 => all.extend(bytes),
                    _ => self.output.push((args[0] as i32, bytes)),
                }
                vec![args[2]]
            }
            "malloc" | "aligned_alloc" => {
                let (align, size) = if name == "malloc" { (16, args[0]) } else { (args[0], args[1]) };
                if size > MOST_BYTES as Bits {
                    return Ok(vec![0]);
                }
                self.open += 1;
                vec![memory.allocate(size as u64, align as u64) as Bits]
            }
            "realloc" => {
                if args[1] > MOST_BYTES as Bits {
                    return Ok(vec![0]);
                }
                let new = memory.allocate(args[1] as u64, 16);
                let before = memory.size(args[0] as u64).map_err(wrong)?;
                memory.copy(new, args[0] as u64, before.min(args[1] as u64)).map_err(wrong)?;
                memory.free(args[0] as u64).map_err(wrong)?;
                vec![new as Bits]
            }
            "free" => {
                if args[0] != 0 {
                    self.open -= 1;
                    memory.free(args[0] as u64).map_err(wrong)?;
                }
                Vec::new()
            }
            "atoi" => {
                let (mut at, mut n) = (args[0] as u64, 0i64);
                while let digit @ b'0'..=b'9' = memory.read(at, 1).map_err(wrong)?[0] {
                    n = n * 10 + (digit - b'0') as i64;
                    at += 1;
                }
                vec![n as u32 as Bits]
            }
            "abort" => return Err(Stop::Ended(134)),
            "exit" => return Err(Stop::Ended(args[0] as i32)),
            _ => return Err(Stop::Unsupported(format!("the function `{name}`"))),
        })
    }
}

/// Runs the `main` of a module as a system does, with these arguments behind the name of the program.
pub fn run_main(m: &Module, args: &[&str], steps: u64) -> (Answer<i32>, C) {
    let mut c = C::default();
    let main = m.functions.iter().position(|f| f.name == "main" && f.is_defined());
    let Some(main) = main else { return (Err(Stop::Unsupported("a module without `main`".into())), c) };
    let mut machine = Machine::new(m, &mut c);
    machine.steps = steps;
    let texts: Vec<u64> = ["program"].iter().chain(args).map(|a| {
        let at = machine.memory.allocate(a.len() as u64 + 1, 1);
        machine.memory.write(at, &[a.as_bytes(), &[0]].concat()).expect("its own memory");
        at
    }).collect();
    let list = machine.memory.allocate(8 * (texts.len() as u64 + 1), 8);
    for (i, t) in texts.iter().chain(&[0]).enumerate() {
        machine.memory.set(list + 8 * i as u64, 8, *t as Bits).expect("its own memory");
    }
    // As in C, `main` need not take them.
    let given = [texts.len() as Bits, list as Bits];
    let done = machine.call(Func(main as u32), &given[..m.functions[main].signature.params.len().min(2)]);
    let done = done.map(|r| r.first().map_or(0, |v| (*v & mask(Type::I32)) as i32));
    (done, c)
}
