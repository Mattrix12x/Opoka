//! Runs code.

use crate::code::*;
use crate::loans::{Loan, Way, ANY};
use crate::memory::{misaligned, Address, Memory, Wrong};
use crate::number::{calculate, clamp, compare, holds};
use crate::order::{Dice, Ordering, Site};
use crate::threads::{Called, Pause, State, Thread};
use opoka_mir::mir::{AtomicOp, BinOp, Convert, Instance};
use opoka_mir::{Layout, Layouts};
use opoka_types::hir::Op;
use opoka_types::ty::{DefId, Ty};
use opoka_types::Program;
use std::collections::HashMap;
use std::rc::Rc;

/// The world outside a program.
pub trait Host {
    /// Writes to a file descriptor. Returns the number of bytes written, or a negative number.
    fn write(&mut self, fd: i32, bytes: &[u8]) -> i64;
    /// Reads at most `count` bytes from a file descriptor.
    fn read(&mut self, fd: i32, count: usize) -> Option<Vec<u8>>;
    /// Whatever else the C library is asked about files and the process. A world without them allows nothing.
    fn system(&mut self, _: Request) -> Result<Reply, u32> {
        Err(NOT_PERMITTED)
    }
}

/// A question to the C library, whose paths are bytes.
#[derive(Debug)]
pub enum Request<'r> {
    Open { path: &'r [u8], flags: u32 },
    Close(i32),
    Seek { fd: i32, offset: i64, from: u32 },
    RemoveFile(&'r [u8]),
    RemoveDirectory(&'r [u8]),
    MakeDirectory(&'r [u8]),
    Rename { from: &'r [u8], to: &'r [u8] },
    Facts { path: &'r [u8], follow: bool },
    Names(&'r [u8]),
    Variable(&'r [u8]),
    CurrentDirectory,
    /// The words that the program was started with.
    Arguments,
    /// The seconds since 1970 and the nanoseconds after them.
    Date,
    /// So many random bytes.
    Random(usize),
}

#[derive(Debug)]
pub enum Reply {
    Number(u64),
    Bytes(Vec<u8>),
    List(Vec<Vec<u8>>),
    Facts { size: u64, mode: u32, modified: (u64, u32) },
}

/// The number of C for something that is not permitted.
pub const NOT_PERMITTED: u32 = 1;
/// That for something that does not exist.
pub const NOT_FOUND: u32 = 2;

/// The calls that a report shows at most.
const CALLS: usize = 8;

/// What the interpreter knows about a trap, beside what machine code says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct About {
    /// The values that a failed `assert` has compared.
    pub sides: Option<(String, String)>,
    /// The places outside the library that have led there, the last one first.
    pub calls: Vec<String>,
}

/// Why a program ended without returning from its first function.
#[derive(Clone, Debug, PartialEq)]
pub enum Stop {
    Trap { what: String, place: String, about: Box<About> },
    /// Unsafe code broke an obligation (UNS-5), in the function named.
    Undefined { what: String, function: String },
    Exit(i32),
    /// It ran for more steps than it was given.
    Fuel,
    Unsupported { message: String, place: String },
    /// A constant asks for something that only a running program can know (CMP-3).
    Unknown { what: String, place: String },
    /// Every thread waits for another one. This says where each of them does.
    Stuck { threads: Vec<String> },
}

/// How far calls can be nested before the stack is exhausted.
const DEPTH: usize = 100_000;
const FUNCTIONS: u64 = 0x7f00_0000_0000_0000;

struct Function {
    instance: Instance,
    code: Option<Rc<Code>>,
}

pub(crate) struct Frame {
    pub code: Rc<Code>,
    pub base: Address,
    pub block: u32,
    /// The next statement in the block.
    pub at: usize,
    pub to: Address,
    pub next: Option<u32>,
    pub fail: Option<(Address, u32)>,
    /// How the caller gets to where the result goes, and an error.
    pub ways: (Way, Way),
    /// What it has been lent until it returns.
    pub held: Vec<Loan>,
    /// The place in the program, outside the library, that has led here.
    pub from: Site,
}

impl Frame {
    pub fn new(code: Rc<Code>, base: Address, to: Address, next: Option<u32>, fail: Option<(Address, u32)>) -> Frame {
        Frame { code, base, block: 0, at: 0, to, next, fail, ways: Default::default(), held: Vec::new(), from: 0 }
    }
    fn site(&self) -> Site {
        (self.code.number as u64) << 40 | (self.block as u64 & 0xf_ffff) << 20 | self.at as u64 & 0xf_ffff
    }
    /// The place that messages name for what happens now.
    fn origin(&self) -> Site {
        if self.code.library && self.from != 0 { self.from } else { self.site() }
    }
}

pub struct Machine<'m, 'p, 'a> {
    pub(crate) program: &'p Program<'a>,
    pub(crate) layouts: &'p Layouts<'p, 'a>,
    pub(crate) host: &'m mut dyn Host,
    pub(crate) memory: Memory,
    functions: Vec<Function>,
    numbers: HashMap<Instance, u32>,
    literals: HashMap<Vec<u8>, Address>,
    statics: HashMap<DefId, Option<Address>>,
    constants: HashMap<Instance, Option<Address>>,
    tables: HashMap<(Ty, Ty), Address>,
    /// The threads of the program. The first one began it.
    pub(crate) threads: Vec<Thread>,
    /// The one that runs.
    pub(crate) now: usize,
    /// Where C keeps the number of the last error of each thread.
    pub(crate) errors: HashMap<usize, Address>,
    /// Whether the program has started a second thread, so that there are several orders to try.
    pub several: bool,
    /// The one of all the possible orders of what threads do in which this program runs. In order 0, each thread runs
    /// for a while.
    pub order: u64,
    /// Chooses when another thread has its turn, and which.
    pub(crate) dice: Option<Dice>,
    /// A thread has begun or has been woken since the last time that another one could have its turn.
    pub(crate) news: bool,
    pub(crate) lowest: i64,
    /// The steps that are left until then in any case.
    pub(crate) turn: u64,
    /// The time that the program has slept, in nanoseconds, and the number of times that threads have waited.
    pub(crate) slept: u64,
    pub(crate) waits: u64,
    /// The steps that are left.
    pub fuel: u64,
    /// When it has to be done.
    pub until: Option<std::time::Instant>,
    pub steps: u64,
    /// How many constants are being calculated. That is the compiler's work, whoever does it.
    pub(crate) constant_depth: u32,
}

type Answer<T> = Result<T, Stop>;

pub(crate) fn mask(v: u128, size: u64) -> u128 {
    if size >= 16 { v } else { v & ((1 << (8 * size)) - 1) }
}

impl<'m, 'p, 'a> Machine<'m, 'p, 'a> {
    pub fn new(program: &'p Program<'a>, layouts: &'p Layouts<'p, 'a>, host: &'m mut dyn Host) -> Machine<'m, 'p, 'a> {
        Machine {
            program,
            layouts,
            host,
            memory: Memory::default(),
            functions: Vec::new(),
            numbers: HashMap::new(),
            literals: HashMap::new(),
            statics: HashMap::new(),
            constants: HashMap::new(),
            tables: HashMap::new(),
            threads: Vec::new(),
            now: 0,
            errors: HashMap::new(),
            several: false,
            order: 0,
            dice: None,
            news: false,
            lowest: 0,
            turn: 0,
            slept: 0,
            waits: 0,
            fuel: u64::MAX,
            until: None,
            steps: 0,
            constant_depth: 0,
        }
    }

    pub(crate) fn confused(&self, what: &str) -> Stop {
        Stop::Unsupported { message: format!("the compiler made code that makes no sense: {what}"), place: String::new() }
    }
    pub(crate) fn layout(&self, t: Ty) -> Answer<Rc<Layout>> {
        self.layouts.of(t).map_err(|_| Stop::Unsupported { message: format!("`{}` has no size that is known, or it is larger than memory", self.layouts.cx.show(t)), place: String::new() })
    }

    // ---- what code refers to ----

    pub(crate) fn function(&mut self, i: Instance) -> u32 {
        if let Some(&n) = self.numbers.get(&i) {
            return n;
        }
        let n = self.functions.len() as u32;
        self.functions.push(Function { instance: i.clone(), code: None });
        self.numbers.insert(i, n);
        n
    }
    pub(crate) fn address_of(&mut self, i: Instance) -> Address {
        FUNCTIONS + 16 * self.function(i) as u64
    }
    pub(crate) fn function_at(&self, a: u128) -> Answer<u32> {
        let n = (a as u64).wrapping_sub(FUNCTIONS) / 16;
        if (a as u64) < FUNCTIONS || n >= self.functions.len() as u64 {
            return Err(self.undefined("something is called that is not a function".into()));
        }
        Ok(n as u32)
    }
    pub(crate) fn code(&mut self, n: u32) -> Answer<Rc<Code>> {
        if let Some(c) = &self.functions[n as usize].code {
            return Ok(c.clone());
        }
        let i = self.functions[n as usize].instance.clone();
        if let Instance::Fn(d, _) = &i
            && self.layouts.cx.is_foreign(*d) {
                return Err(foreign(self.layouts.cx.def(*d).name, ""));
            }
        let mir = opoka_mir::ready(self.program, self.layouts, &i)
            .map_err(|u| Stop::Unsupported { message: u.message, place: opoka_mir::describe(self.layouts.cx, u.pos) })?;
        let c = Rc::new(translate(self, Rc::new(mir), n)?);
        self.functions[n as usize].code = Some(c.clone());
        Ok(c)
    }
    /// A view of bytes that never change: the pointer and the length.
    pub(crate) fn literal(&mut self, bytes: &[u8]) -> Answer<u128> {
        let at = match self.literals.get(bytes) {
            Some(&a) => a,
            None => {
                let a = self.room(bytes.len() as u64, 1)?;
                self.memory.quietly(|m| {
                    if let Ok(to) = m.bytes_mut(a, bytes.len() as u64) {
                        to.copy_from_slice(bytes);
                    }
                });
                self.literals.insert(bytes.to_vec(), a);
                a
            }
        };
        Ok(at as u128 | (bytes.len() as u128) << 64)
    }
    /// Memory for something that is part of the program.
    pub(crate) fn room(&mut self, size: u64, align: u64) -> Answer<Address> {
        let message = || format!("this needs more memory than the {} bytes that the interpreter has", crate::memory::MOST_MEMORY);
        self.memory.quietly(|m| m.allocate(size, align)).ok_or_else(|| Stop::Unsupported { message: message(), place: String::new() })
    }
    /// Memory for the locals of a function that is called at a place.
    pub(crate) fn frame(&mut self, code: &Code, place: &str) -> Answer<Address> {
        let new = self.memory.allocate(code.frame, 16).ok_or_else(|| Stop::Trap { what: "stack exhausted".into(), place: place.into(), about: Box::default() })?;
        self.memory.separate(new, &code.gaps);
        Ok(new)
    }
    pub(crate) fn static_address(&mut self, d: DefId) -> Answer<Address> {
        match self.statics.get(&d) {
            Some(Some(a)) => return Ok(*a),
            Some(None) => return Err(Stop::Unsupported { message: format!("the value of `{}` depends on itself", self.layouts.cx.path(d)), place: String::new() }),
            None => {}
        }
        self.statics.insert(d, None);
        let a = self.evaluate(&Instance::Value(d, Vec::new()))?.0;
        self.statics.insert(d, Some(a));
        Ok(a)
    }
    pub(crate) fn constant(&mut self, i: &Instance) -> Answer<Address> {
        match self.constants.get(i) {
            Some(Some(a)) => return Ok(*a),
            Some(None) => return Err(Stop::Unsupported { message: format!("the value of `{}` depends on itself", opoka_mir::name_of(self.program, i)), place: String::new() }),
            None => {}
        }
        self.constants.insert(i.clone(), None);
        let a = self.evaluate(i)?.0;
        self.constants.insert(i.clone(), Some(a));
        Ok(a)
    }
    pub(crate) fn memory_bytes(&mut self, a: Address, size: u64) -> Answer<Vec<u8>> {
        self.memory.quietly(|m| m.raw(a, size).map(<[u8]>::to_vec)).map_err(|w| self.undefined(w.0))
    }
    /// The memory of a value that has been evaluated, for whoever stores it elsewhere.
    pub fn memory(&self) -> &Memory {
        &self.memory
    }
    pub fn instance_at(&self, a: Address) -> Option<&Instance> {
        self.function_at(a as u128).ok().map(|n| &self.functions[n as usize].instance)
    }
    /// The bytes that a literal starts at an address.
    pub(crate) fn literal_at(&self, a: Address) -> Option<&[u8]> {
        self.literals.iter().find(|l| *l.1 == a).map(|l| l.0.as_slice())
    }
    /// The static whose memory starts at an address.
    pub fn static_at(&self, a: Address) -> Option<DefId> {
        self.statics.iter().find(|s| *s.1 == Some(a)).map(|s| *s.0)
    }

    /// The table of a type as a trait object: the function that destroys it or 0, its size, its
    /// alignment and its methods.
    pub(crate) fn table(&mut self, me: Ty, object: Ty) -> Answer<Address> {
        if let Some(&a) = self.tables.get(&(me, object)) {
            return Ok(a);
        }
        let l = self.layout(me)?;
        let (drop, methods) = opoka_mir::table(self.layouts, me, object);
        let mut words = vec![drop.map_or(0, |i| self.address_of(i)), l.size, l.align];
        words.extend(methods.into_iter().map(|i| self.address_of(i)));
        let a = self.room(8 * words.len() as u64, 8)?;
        for (i, w) in words.into_iter().enumerate() {
            self.memory.quietly(|m| m.write(a + 8 * i as u64, 8, w as u128)).map_err(|w| self.undefined(w.0))?;
        }
        self.tables.insert((me, object), a);
        Ok(a)
    }

    // ---- running ----

    fn undefined(&self, what: String) -> Stop {
        Stop::Undefined { what, function: String::new() }
    }

    /// Runs a function without parameters and gives the place of its result, or of its error with
    /// `true`.
    pub fn evaluate(&mut self, i: &Instance) -> Answer<(Address, bool)> {
        let n = self.function(i.clone());
        let code = self.code(n)?;
        let to = self.room(code.ret.1.max(1), 16)?;
        let error = self.room(code.error.map_or(0, |e| e.1).max(1), 16)?;
        // A constant needs no stack when the program runs.
        let constant = matches!(i, Instance::Value(..));
        let base = if constant { self.room(code.frame, 16)? } else { self.frame(&code, &code.name)? };
        if constant {
            self.memory.separate(base, &code.gaps);
        }
        self.constant_depth += constant as u32;
        let watched = constant && self.memory.watch(false);
        let done = self.go(Frame::new(code, base, to, None, Some((error, 0))));
        self.constant_depth -= constant as u32;
        if constant {
            self.memory.watch(watched);
        }
        let failed = done?;
        Ok(if failed { (error, true) } else { (to, false) })
    }

    /// Runs a function that takes one word.
    pub fn call_with(&mut self, i: &Instance, word: Address) -> Answer<()> {
        let n = self.function(i.clone());
        let code = self.code(n)?;
        let to = self.room(16, 16)?;
        let base = self.frame(&code, &code.name)?;
        self.memory.write(base + code.params[0].0, 8, word as u128).map_err(|w| self.undefined(w.0))?;
        self.go(Frame::new(code, base, to, None, None)).map(|_| ())
    }

    /// Calls a function with numbers.
    fn call_with_numbers(&mut self, i: &Instance, numbers: &[u128]) -> Answer<()> {
        let n = self.function(i.clone());
        let code = self.code(n)?;
        let to = self.room(16, 16)?;
        let base = self.frame(&code, &code.name)?;
        for ((at, size), v) in code.params.iter().zip(numbers) {
            self.memory.write(base + at, *size, *v).map_err(|w| self.undefined(w.0))?;
        }
        self.go(Frame::new(code, base, to, None, None)).map(|_| ())
    }

    /// Runs a thread until its first function returns, or until it waits or another one has its turn.
    pub(crate) fn run(&mut self, t: &mut Thread) -> Answer<Pause> {
        let mut frame = t.stack.pop().expect("a thread has a function that runs until it ends");
        loop {
            let code = frame.code.clone();
            let block = &code.blocks[frame.block as usize];
            // The machine works for one thread alone while it calculates a constant.
            let several = self.threads.len() > 1 && self.constant_depth == 0;
            if frame.at == 0 {
                let spent = block.stmts.len() as u64 + 1;
                self.steps += spent;
                if self.fuel < spent {
                    return Err(Stop::Fuel);
                }
                self.fuel -= spent;
                if self.memory.loans.get_mut().is_full() {
                    let frames = t.stack.iter().chain([&frame]).chain(self.threads.iter().flat_map(|t| &t.stack));
                    let others = frames.flat_map(|f| [f.ways.0.loan, f.ways.1.loan]).collect();
                    self.memory.sweep(others);
                }
                // Asking for the time takes longer than a step.
                if self.steps & 0xf_ffff < spent && self.until.is_some_and(|t| std::time::Instant::now() > t) {
                    return Err(Stop::Fuel);
                }
                if several {
                    if self.turn == 0 {
                        t.stack.push(frame);
                        return Ok(Pause::Turn);
                    }
                    self.turn = self.turn.saturating_sub(spent);
                }
            }
            while let Some(s) = block.stmts.get(frame.at) {
                if several {
                    if s.is_shared() && self.gives_way(t) {
                        t.stack.push(frame);
                        return Ok(Pause::Turn);
                    }
                    self.memory.at(frame.origin());
                }
                self.memory.loans.get_mut().site = frame.origin();
                match self.step(s, frame.base) {
                    Ok(()) => {}
                    Err(f) => return Err(self.stopped(f, &frame, &t.stack)),
                }
                frame.at += 1;
            }
            if several {
                if matches!(block.term, End::Call { who: Who::Host(..), .. }) && self.gives_way(t) {
                    t.stack.push(frame);
                    return Ok(Pause::Turn);
                }
                self.memory.at(frame.origin());
            }
            self.memory.loans.get_mut().site = frame.origin();
            let done = match self.finish(&block.term, &frame) {
                Ok(d) => d,
                Err(f) => return Err(self.stopped(f, &frame, &t.stack)),
            };
            match done {
                Next::Block(b) => (frame.block, frame.at) = (b, 0),
                Next::Wait(state, b) => {
                    (frame.block, frame.at) = (b, 0);
                    t.state = state;
                    t.stack.push(frame);
                    return Ok(Pause::Turn);
                }
                Next::Enter(mut f) => {
                    f.from = frame.origin();
                    if t.stack.len() >= DEPTH {
                        return Err(Stop::Trap { what: "stack exhausted".into(), place: code.name.clone(), about: Box::default() });
                    }
                    t.stack.push(std::mem::replace(&mut frame, f));
                }
                Next::Leave(failed) => {
                    let from = if failed { code.error } else { Some(code.ret) };
                    let to = if failed { frame.fail.map(|f| f.0) } else { Some(frame.to) };
                    self.memory.loans.get_mut().end(&frame.held);
                    let way = if failed { frame.ways.1 } else { frame.ways.0 };
                    let moved = match (from, to) {
                        (Some((at, size)), Some(to)) => self.memory.used(to, size, way, true).and_then(|()| self.memory.copy(to, frame.base + at, size)).and_then(|()| self.memory.release(frame.base)),
                        _ => Err(Wrong("a function fails and nothing expects it".into())),
                    };
                    moved.map_err(|w| self.stopped(Fault::Wrong(w), &frame, &t.stack))?;
                    let (next, fail) = (frame.next, frame.fail);
                    let Some(caller) = t.stack.pop() else { return Ok(Pause::Returned(failed)) };
                    frame = caller;
                    match if failed { fail.map(|f| f.1) } else { next } {
                        Some(b) => (frame.block, frame.at) = (b, 0),
                        None => return Err(self.stopped(Fault::Wrong(Wrong("a function returns that must not".into())), &frame, &t.stack)),
                    }
                }
            }
        }
    }

    /// Why the program stops, with the place if something is undefined.
    fn stopped(&self, f: Fault, frame: &Frame, stack: &[Frame]) -> Stop {
        match f {
            Fault::Stop(Stop::Trap { what, place, mut about }) => {
                let mut calls = stack.iter().rev().filter(|f| !f.code.library);
                about.calls = Vec::new();
                while about.calls.len() < CALLS
                    && let Some(f) = calls.next()
                {
                    about.calls.push(self.place(f.site()));
                }
                if calls.next().is_some() {
                    about.calls.push("..".into());
                }
                Stop::Trap { what, place, about }
            }
            Fault::Stop(s) => s,
            Fault::Wrong(w) => {
                let mut function = self.place(frame.site());
                if frame.origin() != frame.site() {
                    function += &format!("\n  called from {}", self.place(frame.origin()));
                }
                if let Some(r) = self.memory.race() {
                    let other = if r.thread == 0 { "the first thread".into() } else { format!("thread {}", r.thread) };
                    function += &match r.site.filter(|s| *s != 0) {
                        Some(s) => format!("\n  and {other} in {}", self.place(s)),
                        None => format!("\n  and {other}"),
                    };
                }
                if let Some((what, s)) = self.memory.loans.borrow_mut().conflict.take() {
                    function += &format!("\n  and {what} in {}", self.place(s));
                }
                Stop::Undefined { what: w.0, function }
            }
        }
    }
    /// A place in the program in words.
    fn place(&self, s: Site) -> String {
        let (number, block, at) = ((s >> 40) as usize, s >> 20 & 0xf_ffff, s & 0xf_ffff);
        let Some(Function { code: Some(code), .. }) = self.functions.get(number) else { return "the beginning".into() };
        let pos = code.blocks.get(block as usize).and_then(|b| b.places.get(at as usize));
        format!("`{}` at {}", code.name, pos.map(|p| opoka_mir::describe(self.layouts.cx, *p)).unwrap_or_default())
    }

    /// Where a place is, what came with the last pointer to it, and the way there.
    fn find(&self, at: &At, base: Address) -> Result<(Address, u64, Way), Fault> {
        let mut a = base + at.offset;
        let mut extra = 0;
        let mut way = Way::default();
        for s in &at.steps {
            match s {
                Step::Add(n) => a = a.wrapping_add(*n),
                Step::Follow { fat, align, raw } => {
                    self.memory.used(a, if *fat { 16 } else { 8 }, way, false)?;
                    way = Way { loan: self.memory.loan_at(a), raw: *raw };
                    if *fat {
                        extra = self.memory.read(a + 8, 8)? as u64;
                    }
                    a = self.memory.read(a, 8)? as u64;
                    if !a.is_multiple_of(*align) {
                        return Err(Fault::Wrong(misaligned(a, *align)));
                    }
                }
                Step::Element(index, stride) => {
                    let i = self.memory.read(base + index, 8)? as u64;
                    a = a.wrapping_add(i.wrapping_mul(*stride));
                }
            }
        }
        Ok((a, extra, way))
    }
    /// The loan that a pointer was made through.
    fn loan_of(&self, v: &Val, base: Address) -> Result<Loan, Fault> {
        Ok(match v {
            Val::Const(_) => 0,
            Val::At(at, ..) => self.memory.loan_at(self.find(at, base)?.0),
        })
    }
    /// The way to what a raw pointer leads to.
    fn way_of(&self, v: &Val, base: Address) -> Result<Way, Fault> {
        Ok(Way { loan: self.loan_of(v, base)?, raw: true })
    }
    /// Lends what a new borrow leads to, and returns the loan that the borrow has.
    fn lend(&mut self, lends: &Option<Lends>, v: u128, held: bool, of: Loan) -> Loan {
        let Some(l) = lends else { return of };
        let size = if l.view { ((v >> 64) as u64).saturating_mul(l.size) } else { l.size };
        self.memory.lend(v as u64, size, l.exclusive, held, of)
    }

    /// The bytes of a value of at most 16 bytes.
    pub(crate) fn get(&self, v: &Val, base: Address) -> Result<u128, Fault> {
        match v {
            Val::Const(v) => Ok(*v),
            Val::At(at, size, num, valid) => {
                let (a, _, way) = self.find(at, base)?;
                if at.bits.is_none() && *size > 16 {
                    return Err(Fault::Wrong(Wrong("a large value is used as a number".into())));
                }
                self.memory.used(a, *size, way, false)?;
                let v = match at.bits {
                    Some((first, width)) => self.read_bits(a, first, width, *num)?,
                    None => self.memory.read(a, *size)?,
                };
                match valid {
                    Valid::Bool if v > 1 => Err(Fault::Wrong(Wrong(format!("a `bool` is {v}, and not 0 or 1")))),
                    Valid::Char if v > 0x10ffff || (0xd800..0xe000).contains(&v) => Err(Fault::Wrong(Wrong(format!("a `char` is {v:#x}, which is no character")))),
                    _ => Ok(v),
                }
            }
        }
    }
    /// A number, extended to 128 bits as its type does.
    fn number(&self, v: &Val, base: Address, num: Num) -> Result<u128, Fault> {
        let bits = self.get(v, base)?;
        Ok(match num {
            Num::Int(i) => i.wrap(bits),
            _ => bits,
        })
    }
    fn read_bits(&self, a: Address, first: u32, width: u32, num: Num) -> Result<u128, Wrong> {
        let (from, to) = (first / 8, (first + width).div_ceil(8));
        let raw = self.memory.read(a + from as u64, (to - from) as u64)? >> (first % 8);
        let v = if width >= 128 { raw } else { raw & ((1 << width) - 1) };
        Ok(match num {
            Num::Int(i) => i.wrap(v),
            _ => v,
        })
    }
    fn write_bits(&mut self, a: Address, first: u32, width: u32, v: u128) -> Result<(), Wrong> {
        let (from, to) = (first / 8, (first + width).div_ceil(8));
        let (at, size) = (a + from as u64, (to - from) as u64);
        let all = if width >= 128 { u128::MAX } else { (1 << width) - 1 };
        let old = self.memory.read(at, size)?;
        self.memory.write(at, size, old & !(all << (first % 8)) | (v & all) << (first % 8))
    }

    fn put(&mut self, to: &At, base: Address, size: u64, v: u128) -> Result<(), Fault> {
        let (a, _, way) = self.find(to, base)?;
        self.memory.used(a, size, way, true)?;
        if let Some((first, width)) = to.bits {
            return Ok(self.write_bits(a, first, width, v)?);
        }
        Ok(self.memory.write(a, size, mask(v, size))?)
    }
    /// Puts a pointer, and what comes with it, that was made through a loan.
    fn put_pointer(&mut self, to: &At, base: Address, size: u64, v: u128, loan: Loan) -> Result<(), Fault> {
        self.put(to, base, size, v)?;
        if loan != 0 {
            let at = self.find(to, base)?.0;
            self.memory.made_through(at, loan);
        }
        Ok(())
    }
    fn store(&mut self, to: Address, way: Way, size: u64, v: &Val, base: Address) -> Result<(), Fault> {
        match v {
            Val::Const(v) => {
                self.memory.used(to, size, way, true)?;
                Ok(self.memory.write(to, size.min(16), *v)?)
            }
            Val::At(at, _, num, _) => {
                let (from, _, there) = self.find(at, base)?;
                self.memory.used(from, size, there, false)?;
                self.memory.used(to, size, way, true)?;
                if let Some((first, width)) = at.bits {
                    let v = self.read_bits(from, first, width, *num)?;
                    return Ok(self.memory.write(to, size, v)?);
                }
                Ok(self.memory.copy(to, from, size)?)
            }
        }
    }

    fn step(&mut self, s: &Do, base: Address) -> Result<(), Fault> {
        match s {
            Do::Copy { to, value, size } => {
                if to.bits.is_some() {
                    let v = self.get(value, base)?;
                    return self.put(to, base, *size, v);
                }
                let (a, _, way) = self.find(to, base)?;
                self.store(a, way, *size, value, base)
            }
            Do::Borrow { to, of, fat, whole, lends } => {
                let (a, extra, way) = self.find(of, base)?;
                if let Some((size, align)) = whole {
                    self.memory.borrowed(a, *size, *align)?;
                }
                let v = if *fat { a as u128 | (extra as u128) << 64 } else { a as u128 };
                let loan = self.lend(lends, v, false, way.loan);
                self.put_pointer(to, base, if *fat { 16 } else { 8 }, v, loan)
            }
            Do::Trust { to, a, size, align, lends } => {
                let v = self.get(a, base)?;
                if v as u64 == 0 {
                    return Err(Fault::Wrong(Wrong("a null pointer becomes a borrow".into())));
                }
                self.memory.borrowed(v as u64, *size, *align)?;
                let of = self.loan_of(a, base)?;
                let loan = self.lend(lends, v, false, of);
                self.put_pointer(to, base, 8, v, loan)
            }
            Do::Binary { to, op, a, b, num, checked, size } => {
                let (x, y) = (self.number(a, base, *num)?, self.number(b, base, *num)?);
                let v = match num {
                    Num::Float(n) => self.floats(*op, x, y, *n),
                    Num::Int(i) if matches!(op, BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge) => compare(*op, x, y, i.signed()) as u128,
                    Num::Int(i) => {
                        if matches!(op, BinOp::Div | BinOp::Rem) && y == 0 {
                            let t = checked.clone().ok_or_else(|| Wrong("a division by zero that was not checked".into()))?;
                            return Err(Fault::Stop(Stop::Trap { what: "division by zero".into(), place: t.place, about: Box::default() }));
                        }
                        if let (BinOp::Shl | BinOp::Shr, Some(t)) = (op, checked)
                            && y >= i.bits() as u128 {
                                return Err(Fault::Stop(Stop::Trap { what: "shift by more than the width allows".into(), place: t.place.clone(), about: Box::default() }));
                            }
                        let (v, over) = calculate(*op, x, y, *i);
                        if let (true, Some(t)) = (over, checked) {
                            return Err(t.stop());
                        }
                        v
                    }
                    Num::Raw => return Err(Fault::Wrong(Wrong("arithmetic on something that is not a number".into()))),
                };
                self.put(to, base, *size, v)
            }
            Do::Overflowing { op, a, b, int, value, overflow } => {
                let (x, y) = (self.number(a, base, Num::Int(*int))?, self.number(b, base, Num::Int(*int))?);
                let (v, over) = calculate(*op, x, y, *int);
                self.put(value, base, int.size(), v)?;
                self.put(overflow, base, 1, over as u128)
            }
            Do::Neg { to, a, num, checked, size } => {
                let x = self.number(a, base, *num)?;
                let v = match num {
                    Num::Float(32) => x ^ 1 << 31,
                    Num::Float(_) => x ^ 1 << 63,
                    Num::Int(i) => {
                        let (v, over) = calculate(BinOp::Sub, 0, x, *i);
                        if let (true, Some(t)) = (over, checked) {
                            return Err(t.stop());
                        }
                        v
                    }
                    Num::Raw => return Err(Fault::Wrong(Wrong("arithmetic on something that is not a number".into()))),
                };
                self.put(to, base, *size, v)
            }
            Do::Not { to, a, num, size } => {
                let x = self.number(a, base, *num)?;
                let v = if let Num::Int(i) = num { i.wrap(!x) } else { x ^ 1 };
                self.put(to, base, *size, v)
            }
            Do::Number { to, a, place } => {
                let x = self.number(a, base, Num::Raw)?;
                if self.constant_depth > 0 && crate::memory::is_ours(x as Address) {
                    return Err(Fault::Stop(Stop::Unknown { what: "it depends on where the program will be in memory".into(), place: place.clone() }));
                }
                self.put_pointer(to, base, 8, x, ANY)
            }
            Do::Pointer { to, a } => {
                let x = self.get(a, base)?;
                self.put_pointer(to, base, 8, x, ANY)
            }
            Do::Convert { to, how, a, from, into, size } => {
                if *how == Convert::Bits {
                    let (t, _, way) = self.find(to, base)?;
                    return self.store(t, way, *size, a, base);
                }
                let x = self.number(a, base, *from)?;
                let v = match (how, from, into) {
                    (Convert::Int, _, Num::Int(i)) => i.wrap(x),
                    (Convert::IntToFloat, Num::Int(i), Num::Float(n)) => match (n, i.signed()) {
                        (32, true) => (x as i128 as f32).to_bits() as u128,
                        (32, false) => (x as f32).to_bits() as u128,
                        (_, true) => (x as i128 as f64).to_bits() as u128,
                        (_, false) => (x as f64).to_bits() as u128,
                    },
                    (Convert::Float, Num::Float(a), Num::Float(b)) => match (a, b) {
                        (32, 64) => (f32::from_bits(x as u32) as f64).to_bits() as u128,
                        (64, 32) => (f64::from_bits(x as u64) as f32).to_bits() as u128,
                        _ => x,
                    },
                    (Convert::FloatToInt, Num::Float(n), Num::Int(i)) => clamp(to_f64(x, *n), *i),
                    _ => return Err(Fault::Wrong(Wrong("a conversion that does not exist".into()))),
                };
                self.put(to, base, *size, v)
            }
            Do::Math { to, op, a, num, size } => {
                let x = self.number(a, base, *num)?;
                let v = match num {
                    Num::Float(n) => {
                        let f = to_f64(x, *n);
                        let v = match op {
                            Op::Abs => f.abs(),
                            Op::Sqrt if *n == 32 => return self.put(to, base, *size, f32::from_bits(x as u32).sqrt().to_bits() as u128),
                            Op::Sqrt => f.sqrt(),
                            Op::Floor => f.floor(),
                            Op::Ceil => f.ceil(),
                            Op::Round => f.round(),
                            _ => f.trunc(),
                        };
                        from_f64(v, *n)
                    }
                    Num::Int(i) => {
                        let bits = if i.bits() == 128 { x } else { x & ((1 << i.bits()) - 1) };
                        match op {
                            Op::CountOnes => bits.count_ones() as u128,
                            Op::LeadingZeros => (bits.leading_zeros() - (128 - i.bits())) as u128,
                            _ => bits.trailing_zeros().min(i.bits()) as u128,
                        }
                    }
                    Num::Raw => return Err(Fault::Wrong(Wrong("arithmetic on something that is not a number".into()))),
                };
                self.put(to, base, *size, v)
            }
            Do::New { to, parts, tag, null } => {
                let (a, _, way) = self.find(to, base)?;
                for (offset, size, v) in parts {
                    self.store(a + offset, way, *size, v, base)?;
                }
                if let Some((size, tag)) = tag {
                    self.memory.used(a, *size, way, true)?;
                    self.memory.write(a, *size, *tag)?;
                }
                if let Some(pointer) = null {
                    self.memory.used(a + pointer, 8, way, true)?;
                    self.memory.write(a + pointer, 8, 0)?;
                }
                Ok(())
            }
            Do::Bits { to, parts, size } => {
                let mut whole = 0u128;
                for (first, width, v) in parts {
                    let v = self.get(v, base)?;
                    whole |= (if *width >= 128 { v } else { v & ((1 << width) - 1) }) << first;
                }
                self.put(to, base, *size, whole)
            }
            Do::Repeat { to, value, size, count } => {
                let (a, _, way) = self.find(to, base)?;
                if *count != 0 {
                    self.memory.used(a, size.saturating_mul(*count), way, true)?;
                    self.store(a, way, *size, value, base)?;
                }
                Ok(self.memory.repeat(a, *size, *count)?)
            }
            Do::Constants { to, from, size, count } => {
                let (a, _, way) = self.find(to, base)?;
                if *count != 0 {
                    self.memory.used(a, size.saturating_mul(*count), way, true)?;
                    self.memory.copy(a, *from, *size)?;
                }
                Ok(self.memory.repeat(a, *size, *count)?)
            }
            Do::Variant { to, of, tags } => {
                let (a, _, way) = self.find(of, base)?;
                let v = match tags {
                    Tags::Tag(size, tags) => {
                        self.memory.used(a, *size, way, false)?;
                        let tag = self.memory.read(a, *size)?;
                        tags.iter().position(|t| *t == tag).ok_or_else(|| Wrong(format!("the tag {tag} names no variant")))? as u128
                    }
                    Tags::Pointer(offset, payload) => {
                        self.memory.used(a + offset, 8, way, false)?;
                        let there = self.memory.read(a + offset, 8)? != 0;
                        if there { *payload as u128 } else { 1 - *payload as u128 }
                    }
                };
                self.put(to, base, 4, v)
            }
            Do::Pair { to, a, b, view, lends } => {
                let of = self.loan_of(a, base)?;
                let (a, b) = (mask(self.get(a, base)?, 8), mask(self.get(b, base)?, 8));
                if let Some((size, align)) = view {
                    self.memory.borrowed(a as u64, (b as u64).saturating_mul(*size), *align)?;
                }
                let loan = self.lend(lends, a | b << 64, false, of);
                self.put_pointer(to, base, 16, a | b << 64, loan)
            }
            Do::Half { to, a, second } => {
                let v = self.get(a, base)?;
                let loan = if *second { 0 } else { self.loan_of(a, base)? };
                self.put_pointer(to, base, 8, if *second { v >> 64 } else { v }, loan)
            }
            Do::SizeOf { to, a, fixed, align } => {
                let v = match fixed {
                    Some(n) => *n as u128,
                    None => {
                        let table = (self.get(a, base)? >> 64) as u64;
                        self.memory.read(table + if *align { 16 } else { 8 }, 8)?
                    }
                };
                self.put(to, base, 8, v)
            }
            Do::Offset { to, p, n, size } => {
                let loan = self.loan_of(p, base)?;
                let (p, n) = (self.get(p, base)? as u64, self.get(n, base)? as u64);
                let to_there = self.memory.moved(p, n.wrapping_mul(*size) as i64)?;
                self.put_pointer(to, base, 8, to_there as u128, loan)
            }
            Do::CopyMemory { to, from, count, size, align } => {
                let (there, here) = (self.way_of(from, base)?, self.way_of(to, base)?);
                let (to, from, count) = (self.get(to, base)? as u64, self.get(from, base)? as u64, self.get(count, base)? as u64);
                if let Some(a) = [to, from].into_iter().find(|a| count > 0 && !a.is_multiple_of(*align)) {
                    return Err(Fault::Wrong(misaligned(a, *align)));
                }
                let size = count.wrapping_mul(*size);
                self.memory.used(from, size, there, false)?;
                self.memory.used(to, size, here, true)?;
                Ok(self.memory.copy(to, from, size)?)
            }
            Do::FillMemory { to, byte, count, size, align } => {
                let way = self.way_of(to, base)?;
                let (to, byte, count) = (self.get(to, base)? as u64, self.get(byte, base)? as u8, self.get(count, base)? as u64);
                if count > 0 && !to.is_multiple_of(*align) {
                    return Err(Fault::Wrong(misaligned(to, *align)));
                }
                self.memory.used(to, count.wrapping_mul(*size), way, true)?;
                self.memory.bytes_mut(to, count.wrapping_mul(*size))?.fill(byte);
                Ok(())
            }
            Do::Assert { cond, trouble, sides } => {
                if mask(self.get(cond, base)?, 1) != 0 {
                    return Ok(());
                }
                let sides = sides.as_ref().and_then(|s| self.sides(s, base));
                Err(Fault::Stop(Stop::Trap { what: trouble.what.clone(), place: trouble.place.clone(), about: Box::new(About { sides, calls: Vec::new() }) }))
            }
            Do::Store { p, v, size } => {
                let way = self.way_of(p, base)?;
                let p = self.get(p, base)? as u64;
                self.store(p, way, *size, v, base)
            }
            Do::Load { to, p, size } => {
                let there = self.way_of(p, base)?;
                let p = self.get(p, base)? as u64;
                let (a, _, way) = self.find(to, base)?;
                self.memory.used(p, *size, there, false)?;
                self.memory.used(a, *size, way, true)?;
                Ok(self.memory.copy(a, p, *size)?)
            }
            Do::AtomicStore { p, v, size, order } => {
                let way = self.way_of(p, base)?;
                let (p, v, order) = (self.get(p, base)? as u64, self.get(v, base)?, self.ordering(order, base)?);
                self.memory.used(p, *size, way, true)?;
                Ok(self.memory.store(p, *size, order, v)?)
            }
            Do::AtomicLoad { to, p, size, order } => {
                let way = self.way_of(p, base)?;
                let (p, order) = (self.get(p, base)? as u64, self.ordering(order, base)?);
                self.memory.used(p, *size, way, false)?;
                let v = self.memory.load(p, *size, order, false)?;
                self.put_pointer(to, base, *size, v, unknown(v))
            }
            Do::Fence(order) => {
                let order = self.ordering(order, base)?;
                self.memory.fence(order);
                Ok(())
            }
            Do::Yield => {
                self.turn = 0;
                Ok(())
            }
            Do::Atomic { to, op, p, v, int, size, order } => {
                let way = self.way_of(p, base)?;
                let p = self.get(p, base)? as u64;
                self.memory.used(p, *size, way, true)?;
                let v = self.get(v, base)?;
                let order = self.ordering(order, base)?;
                let old = self.memory.quietly(|m| m.read(p, *size))?;
                let new = match op {
                    AtomicOp::Swap => v,
                    AtomicOp::Add => int.wrap(old.wrapping_add(v)),
                    AtomicOp::Sub => int.wrap(old.wrapping_sub(v)),
                    AtomicOp::And => old & v,
                    AtomicOp::Or => old | v,
                    AtomicOp::Xor => old ^ v,
                    AtomicOp::Min | AtomicOp::Max => {
                        let (old, v) = (int.wrap(old), int.wrap(v));
                        let less = if int.signed() { (v as i128) < old as i128 } else { v < old };
                        if less == (*op == AtomicOp::Min) { v } else { old }
                    }
                };
                self.memory.exchange(p, *size, order, new)?;
                self.put_pointer(to, base, *size, old, unknown(old))
            }
            // The program calculates in the way that every processor knows.
            Do::Feature { to, .. } if self.constant_depth == 0 => self.put(to, base, 1, 0),
            Do::Feature { place, .. } => Err(Fault::Stop(Stop::Unknown { what: "it depends on the processor that the program runs on".into(), place: place.clone() })),
            Do::Asm(place) => Err(Fault::Stop(Stop::Unsupported { message: "the interpreter does not know the processor's instructions; `--native` runs inline assembly".into(), place: place.clone() })),
            Do::ExchangeIf { to, p, a, b, size, success, failure } => {
                let way = self.way_of(p, base)?;
                let p = self.get(p, base)? as u64;
                let (success, failure) = (self.ordering(success, base)?, self.ordering(failure, base)?);
                let old = self.memory.quietly(|m| m.read(p, *size))?;
                let same = old == mask(self.get(a, base)?, *size);
                self.memory.used(p, *size, way, same)?;
                if same {
                    let b = self.get(b, base)?;
                    self.memory.exchange(p, *size, success, b)?;
                } else {
                    self.memory.load(p, *size, failure, true)?;
                }
                self.put_pointer(to, base, *size, old, unknown(old))
            }
        }
    }
    fn ordering(&self, v: &Val, base: Address) -> Result<Ordering, Fault> {
        Ordering::of(self.get(v, base)?).ok_or_else(|| Fault::Wrong(Wrong("an ordering that does not exist".into())))
    }

    fn floats(&self, op: BinOp, x: u128, y: u128, n: u8) -> u128 {
        let order = |a: f64, b: f64| holds(op, a.partial_cmp(&b)) as u128;
        if n == 32 {
            let (a, b) = (f32::from_bits(x as u32), f32::from_bits(y as u32));
            let v = match op {
                BinOp::Add => a + b,
                BinOp::Sub => a - b,
                BinOp::Mul => a * b,
                BinOp::Div => a / b,
                BinOp::Rem => a % b,
                _ => return order(a as f64, b as f64),
            };
            return v.to_bits() as u128;
        }
        let (a, b) = (f64::from_bits(x as u64), f64::from_bits(y as u64));
        let v = match op {
            BinOp::Add => a + b,
            BinOp::Sub => a - b,
            BinOp::Mul => a * b,
            BinOp::Div => a / b,
            BinOp::Rem => a % b,
            _ => return order(a, b),
        };
        v.to_bits() as u128
    }

    // ---- the end of a block ----

    fn finish(&mut self, t: &End, frame: &Frame) -> Result<Next, Fault> {
        let base = frame.base;
        Ok(match t {
            End::Goto(b) => Next::Block(*b),
            End::Switch(v, cases, other) => {
                let num = if let Val::At(_, _, n, _) = v { *n } else { Num::Raw };
                let v = self.number(v, base, num)?;
                Next::Block(cases.iter().find(|c| c.0 == v).map_or(*other, |c| c.1))
            }
            End::Return => Next::Leave(false),
            End::Fail => Next::Leave(true),
            End::Unreachable => return Err(Fault::Wrong(Wrong("code runs that cannot be reached".into()))),
            End::Trap(t, message) => {
                let what = match message {
                    Some(v) => {
                        let v = self.get(v, base)?;
                        String::from_utf8_lossy(self.memory.bytes(v as u64, (v >> 64) as u64)?).into_owned()
                    }
                    None => t.what.clone(),
                };
                return Err(Fault::Stop(Stop::Trap { what, place: t.place.clone(), about: Box::default() }));
            }
            End::Drop { of, what, next } => {
                let (a, extra, way) = self.find(of, base)?;
                let f = match what {
                    What::Known(f) => *f,
                    What::Object => {
                        let drop = self.memory.read(extra, 8)?;
                        if drop == 0 {
                            return Ok(Next::Block(*next));
                        }
                        self.function_at(drop).map_err(Fault::Stop)?
                    }
                };
                let code = self.code(f).map_err(Fault::Stop)?;
                let new = self.frame(&code, &frame.code.name).map_err(Fault::Stop)?;
                self.memory.write(new + code.params[0].0, 8, a as u128)?;
                self.memory.made_through(new + code.params[0].0, way.loan);
                // Nothing looks at the result, which is empty.
                let held = self.hold(&code, new)?;
                Next::Enter(Frame { held, ..Frame::new(code, new, base, Some(*next), None) })
            }
            End::Call { who, args, to, next, fail } => {
                let mut first = None;
                let mut skip = 0;
                let f = match who {
                    Who::Known(f) => *f,
                    Who::Host(name, place) => {
                        let mut values = Vec::new();
                        for (v, _) in args {
                            values.push(self.get(v, base)?);
                        }
                        let (to, _, way) = self.find(to, base)?;
                        if matches!(name.as_str(), "free" | "realloc") && values[0] != 0 {
                            self.memory.given_back(values[0] as u64, self.way_of(&args[0].0, base)?)?;
                        }
                        let called = self.host_call(name, &values, to, place)?;
                        let next = next.ok_or_else(|| Fault::Wrong(Wrong("a function returns that must not".into())))?;
                        return Ok(match called {
                            Called::Gives(v, size) => {
                                self.memory.used(to, size, way, true)?;
                                self.memory.write(to, size, v)?;
                                Next::Block(next)
                            }
                            Called::Waits(state) => Next::Wait(state, next),
                        });
                    }
                    Who::Virtual(slot) => {
                        let object = self.get(&args[0].0, base)?;
                        let table = (object >> 64) as u64;
                        first = Some((mask(object, 8), self.loan_of(&args[0].0, base)?));
                        skip = 1;
                        let f = self.memory.read(table + 24 + 8 * *slot as u64, 8)?;
                        self.function_at(f).map_err(Fault::Stop)?
                    }
                    Who::Pointer(v) => {
                        let f = self.get(v, base)?;
                        self.function_at(f).map_err(Fault::Stop)?
                    }
                    Who::Callable(v) => {
                        let pair = self.get(v, base)?;
                        first = Some((mask(pair, 8), self.loan_of(v, base)?));
                        self.function_at(pair >> 64).map_err(Fault::Stop)?
                    }
                };
                let code = self.code(f).map_err(Fault::Stop)?;
                if code.params.len() != args.len() - skip + first.is_some() as usize {
                    return Err(Fault::Wrong(Wrong(format!("`{}` is called with {} arguments", code.name, args.len()))));
                }
                let new = self.frame(&code, &frame.code.name).map_err(Fault::Stop)?;
                let mut params = code.params.iter();
                if let Some((v, loan)) = first {
                    let at = new + params.next().expect("counted above").0;
                    self.memory.write(at, 8, v)?;
                    self.memory.made_through(at, loan);
                }
                for ((v, size), (offset, _)) in args[skip..].iter().zip(params) {
                    self.store(new + offset, Way::default(), *size, v, base)?;
                }
                let held = self.hold(&code, new)?;
                let (to, _, way) = self.find(to, base)?;
                let mut ways = (way, Way::default());
                let fail = match fail {
                    Some((p, b)) => {
                        let (to, _, way) = self.find(p, base)?;
                        ways.1 = way;
                        Some((to, *b))
                    }
                    None => None,
                };
                Next::Enter(Frame { ways, held, ..Frame::new(code, new, to, *next, fail) })
            }
        })
    }

    /// A function that begins has what its parameters lend it for itself, until it returns.
    fn hold(&mut self, code: &Code, base: Address) -> Result<Vec<Loan>, Fault> {
        let mut held = Vec::new();
        for (lends, (offset, size)) in code.lends.iter().zip(&code.params) {
            if lends.is_some() {
                let at = base + offset;
                let (v, of) = (self.memory.read(at, *size)?, self.memory.loan_at(at));
                let loan = self.lend(lends, v, true, of);
                if loan != of {
                    self.memory.made_through(at, loan);
                    held.push(loan);
                }
            }
        }
        Ok(held)
    }

    /// The functions of the system that the library declares. What one gives goes to `to`.
    fn host_call(&mut self, name: &str, args: &[u128], to: Address, place: &str) -> Result<Called, Fault> {
        let given = match name {
            "malloc" => self.memory.allocate(args[0] as u64, 16).unwrap_or(0) as u128,
            "aligned_alloc" => self.memory.allocate(args[1] as u64, args[0] as u64).unwrap_or(0) as u128,
            "realloc" => self.memory.reallocate(args[0] as u64, args[1] as u64, 16)?.unwrap_or(0) as u128,
            "free" => {
                self.memory.release(args[0] as u64)?;
                return Ok(Called::Gives(0, 0));
            }
            "write" => {
                let bytes = self.memory.bytes(args[1] as u64, args[2] as u64)?;
                let count = self.host.write(args[0] as i32, bytes);
                if count < 0 {
                    self.fails(5)?;
                }
                count as u64 as u128
            }
            "read" => match self.host.read(args[0] as i32, args[2] as usize) {
                Some(bytes) => {
                    let count = bytes.len().min(args[2] as usize);
                    self.memory.bytes_mut(args[1] as u64, count as u64)?.copy_from_slice(&bytes[..count]);
                    count as u128
                }
                None => {
                    self.fails(5)?;
                    u64::MAX as u128
                }
            },
            "abort" => return Err(Fault::Stop(Stop::Exit(134))),
            "exit" => return Err(Fault::Stop(Stop::Exit(args[0] as i32 & 0xff))),
            _ => match self.file_call(name, args)? {
                // The others give an `int`.
                Some(given) => return Ok(Called::Gives(given, if matches!(name, "lseek" | "opendir" | "readdir" | "getenv" | "getcwd") { 8 } else { 4 })),
                None => return self.thread_call(name, args, to)?.ok_or_else(|| Fault::Stop(foreign(name, place))),
            },
        };
        Ok(Called::Gives(given, 8))
    }

    /// The bytes before the first 0.
    fn text(&mut self, at: u128) -> Result<Vec<u8>, Fault> {
        let mut out = Vec::new();
        loop {
            match self.memory.read(at as u64 + out.len() as u64, 1)? as u8 {
                0 => return Ok(out),
                b => out.push(b),
            }
        }
    }

    /// Memory that belongs to the C library and holds these bytes, with a 0 behind them. Its size is a multiple of 8, as that of a name
    /// in a directory is on Linux.
    fn lent(&mut self, before: usize, bytes: &[u8]) -> Result<Address, Fault> {
        let size = (before + bytes.len() + 1).next_multiple_of(8);
        let at = self.room(size as u64, 8).map_err(Fault::Stop)?;
        let to = self.memory.bytes_mut(at, size as u64)?;
        to.fill(0);
        to[before..before + bytes.len()].copy_from_slice(bytes);
        Ok(at)
    }

    /// The functions of the C library for files and for what is around a program.
    fn file_call(&mut self, name: &str, args: &[u128]) -> Result<Option<u128>, Fault> {
        const FAILED: u128 = u64::MAX as u128;
        let reply = match name {
            "open" => {
                let path = self.text(args[0])?;
                self.host.system(Request::Open { path: &path, flags: args[1] as u32 })
            }
            "close" => self.host.system(Request::Close(args[0] as i32)),
            "lseek" => self.host.system(Request::Seek { fd: args[0] as i32, offset: args[1] as i64, from: args[2] as u32 }),
            "unlink" | "rmdir" | "mkdir" => {
                let path = self.text(args[0])?;
                self.host.system(match name {
                    "unlink" => Request::RemoveFile(&path),
                    "rmdir" => Request::RemoveDirectory(&path),
                    _ => Request::MakeDirectory(&path),
                })
            }
            "rename" => {
                let (from, to) = (self.text(args[0])?, self.text(args[1])?);
                self.host.system(Request::Rename { from: &from, to: &to })
            }
            "statx" => {
                let path = self.text(args[1])?;
                let reply = self.host.system(Request::Facts { path: &path, follow: args[2] as u32 & 0x100 == 0 });
                if let Ok(Reply::Facts { size, mode, modified }) = &reply {
                    let at = args[4] as u64;
                    self.memory.write(at + 28, 2, *mode as u128)?;
                    self.memory.write(at + 40, 8, *size as u128)?;
                    self.memory.write(at + 112, 8, modified.0 as u128)?;
                    self.memory.write(at + 120, 4, modified.1 as u128)?;
                }
                reply
            }
            "opendir" => {
                let path = self.text(args[0])?;
                match self.host.system(Request::Names(&path)) {
                    Ok(Reply::List(names)) => {
                        // The first word is the place of the next name, and each name has that of the one after it.
                        let mut next = 0;
                        for n in names.iter().rev() {
                            let entry = self.lent(8 + 19, n)?;
                            self.memory.write(entry, 8, next as u128)?;
                            next = entry;
                        }
                        let directory = self.lent(8, b"")?;
                        self.memory.write(directory, 8, next as u128)?;
                        Ok(Reply::Number(directory))
                    }
                    reply => reply,
                }
            }
            "readdir" => {
                let entry = self.memory.read(args[0] as u64, 8)?;
                if entry != 0 {
                    let next = self.memory.read(entry as u64, 8)?;
                    self.memory.write(args[0] as u64, 8, next)?;
                }
                return Ok(Some(if entry == 0 { 0 } else { entry + 8 }));
            }
            "closedir" => return Ok(Some(0)),
            "getentropy" => match self.host.system(Request::Random(args[1] as usize)) {
                Ok(Reply::Bytes(b)) if b.len() as u128 == args[1] => {
                    self.memory.bytes_mut(args[0] as u64, b.len() as u64)?.copy_from_slice(&b);
                    return Ok(Some(0));
                }
                Err(e) => Err(e),
                _ => return Ok(Some(FAILED)),
            },
            "getenv" => {
                let name = self.text(args[0])?;
                match self.host.system(Request::Variable(&name)) {
                    Ok(Reply::Bytes(b)) => return Ok(Some(self.lent(0, &b)? as u128)),
                    _ => return Ok(Some(0)),
                }
            }
            "getcwd" => match self.host.system(Request::CurrentDirectory) {
                Ok(Reply::Bytes(b)) if b.len() < args[1] as usize => {
                    self.memory.bytes_mut(args[0] as u64, b.len() as u64)?.copy_from_slice(&b);
                    self.memory.write(args[0] as u64 + b.len() as u64, 1, 0)?;
                    return Ok(Some(args[0]));
                }
                _ => return Ok(Some(0)),
            },
            "clock_gettime" if args[0] == 0 => {
                if let Ok(Reply::Facts { modified, .. }) = self.host.system(Request::Date) {
                    self.memory.write(args[1] as u64, 8, modified.0 as u128)?;
                    self.memory.write(args[1] as u64 + 8, 8, modified.1 as u128)?;
                }
                return Ok(Some(0));
            }
            _ => return Ok(None),
        };
        Ok(Some(match reply {
            Ok(Reply::Number(n)) => n as u128,
            Ok(_) => 0,
            Err(e) => {
                self.fails(e)?;
                if name == "opendir" { 0 } else { FAILED }
            }
        }))
    }

    /// Gives the program the words that it was started with, if it can ask for them.
    pub(crate) fn keep_arguments(&mut self, keep: &Instance) -> Answer<()> {
        let Ok(Reply::List(words)) = self.host.system(Request::Arguments) else { return Ok(()) };
        let wrong = |f: Fault| match f {
            Fault::Stop(s) => s,
            Fault::Wrong(w) => Stop::Undefined { what: w.0, function: String::new() },
        };
        let list = self.room(8 * words.len() as u64 + 8, 8)?;
        for (i, w) in words.iter().enumerate() {
            let at = self.lent(0, w).map_err(wrong)?;
            self.memory.write(list + 8 * i as u64, 8, at as u128).map_err(|w| wrong(w.into()))?;
        }
        self.call_with_numbers(keep, &[words.len() as u128, list as u128])
    }
}


/// The loan of a value that comes out of an atomic access.
fn unknown(v: u128) -> Loan {
    if crate::memory::is_ours(v as u64) { ANY } else { 0 }
}

fn foreign(name: &str, place: &str) -> Stop {
    Stop::Unsupported { message: format!("the interpreter cannot call the foreign function `{name}`; `--native` runs the program as machine code, which can"), place: place.into() }
}

fn to_f64(bits: u128, n: u8) -> f64 {
    if n == 32 { f32::from_bits(bits as u32) as f64 } else { f64::from_bits(bits as u64) }
}
fn from_f64(v: f64, n: u8) -> u128 {
    if n == 32 { (v as f32).to_bits() as u128 } else { v.to_bits() as u128 }
}

impl Trouble {
    fn stop(&self) -> Fault {
        Fault::Stop(Stop::Trap { what: self.what.clone(), place: self.place.clone(), about: Box::default() })
    }
}

enum Next {
    Block(u32),
    Enter(Frame),
    Leave(bool),
    /// The thread waits, and then goes on with a block.
    Wait(State, u32),
}

pub(crate) enum Fault {
    Stop(Stop),
    Wrong(Wrong),
}

impl From<Wrong> for Fault {
    fn from(w: Wrong) -> Fault {
        Fault::Wrong(w)
    }
}
