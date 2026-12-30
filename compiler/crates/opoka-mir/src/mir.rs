//! Functions as graphs of blocks. Every operation is explicit: moves and copies, borrows, checks that
//! can trap, destruction, and what happens when a call fails.

use opoka_types::hir::Op;
pub use opoka_types::hir::{AsmOptions, BinOp, Register};
use opoka_types::ty::{Arg, DefId, FnTy, TraitRef, Ty};
pub use crate::tasks::Task;
use std::rc::Rc;

pub type Local = u32;
pub type Bb = u32;

/// A place in the source: a module and an offset in its text.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Pos {
    pub module: u32,
    pub start: u32,
    pub end: u32,
}

/// A function that code can call: a declared one with its arguments, or one that the compiler makes.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Instance {
    Fn(DefId, Vec<Arg>),
    /// The body of a closure. Its first parameter is the closure, by borrow or by value.
    Closure(u32, Vec<Arg>),
    /// Destroys the value behind a `PtrMut[T]`.
    Drop(Ty),
    /// A method of a trait that the language implements for a type.
    Provided(DefId, Ty, Vec<Arg>),
    /// Calls the closure or the function pointer behind its first parameter: the code half of a
    /// borrowed closure, `&fn(..)`.
    Call(Ty),
    /// The code of a closure that captures nothing, as a function pointer.
    Bare(u32, Vec<Arg>),
    /// The value of a constant or of a static, as a function without parameters.
    Value(DefId, Vec<Arg>),
    /// What the compiler makes of a function that can pause.
    Task(Task, Box<Instance>),
}

#[derive(Clone, Debug)]
pub struct Mir {
    pub name: String,
    /// The result, then the parameters, then everything else.
    pub locals: Vec<LocalDecl>,
    pub params: usize,
    /// Holds the error when the function fails.
    pub error: Option<Local>,
    /// The counters of loops over views: each goes through a view once, so what a loop borrows in one
    /// round is not what it borrows in the next.
    pub counters: Vec<Local>,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug)]
pub struct LocalDecl {
    pub ty: Ty,
    /// The name in the source. Temporaries have none.
    pub name: Option<String>,
    pub pos: Pos,
    /// Whether the source says `static` for its type, which `ty` leaves out.
    pub lasts: bool,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub term: Term,
    pub pos: Pos,
    /// The block ends a scope because something leaves it early: a `return`, a `fail`, a `break`, a
    /// `continue` or a call that fails.
    pub leaving: bool,
}

impl Block {
    pub fn new(term: Term, pos: Pos) -> Block {
        Block { stmts: Vec::new(), term, pos, leaving: false }
    }
}

#[derive(Clone, Debug)]
pub struct Stmt {
    pub kind: StmtKind,
    pub pos: Pos,
}

#[derive(Clone, Debug)]
pub enum StmtKind {
    Assign(Place, Rvalue),
    /// Calculates modulo 2^N, and says whether the exact result is another.
    Overflowing { op: BinOp, a: Operand, b: Operand, value: Place, overflow: Place },
    /// Traps unless the operand is `true`.
    Assert(Operand, Trap),
    /// Moves the bytes of `count` values; the places may overlap.
    CopyMemory { to: Operand, from: Operand, count: Operand, ty: Ty },
    /// Gives every byte of `count` values the same value.
    FillMemory { to: Operand, byte: Operand, count: Operand, ty: Ty },
    /// The local ends: nothing may refer to it any more.
    End(Local),
    /// A pattern for this variant has taken a linear value apart, which consumes it (TYP-31). Only in
    /// graphs that are checked, as the next one.
    Open(Place, u32),
    /// Until the local is used, nothing may change what the place holds or leads to: a guard of a
    /// `match` runs between the test of a pattern and the binding of its names.
    Watch(Local, Place),
    /// Tells the processor that the program waits in a loop.
    SpinHint,
    /// Stores a number or a pointer at once. The last operand is the order, a `core.sync.Ordering`, as
    /// in the other atomic operations.
    AtomicStore(Operand, Operand, Operand),
    /// Orders the accesses around it. `true` says that only a signal handler on the same thread sees
    /// them, so that no instruction is needed.
    Fence(Operand, bool),
    /// Stores behind a pointer exactly once, as it stands here (HW-1).
    VolatileStore(Operand, Operand),
    Asm(Box<Asm>),
}

/// Instructions in the target's own language (HW-3).
#[derive(Clone, Debug)]
pub struct Asm {
    pub template: Rc<str>,
    pub operands: Vec<AsmOperand>,
    pub options: AsmOptions,
}

/// An operand that takes a value, gives one or both, or whose register is only overwritten.
#[derive(Clone, Debug)]
pub struct AsmOperand {
    pub register: Register,
    pub input: Option<Operand>,
    /// A whole local.
    pub output: Option<Local>,
    /// All inputs have been read when it is written.
    pub late: bool,
}

impl StmtKind {
    /// What a statement reads, apart from the places in [`Rvalue`]s such as `Ref`.
    pub fn operands(&self) -> Vec<&Operand> {
        match self {
            StmtKind::Assign(_, r) => Mir::reads(r),
            StmtKind::Overflowing { a, b, .. } | StmtKind::VolatileStore(a, b) => vec![a, b],
            StmtKind::Assert(o, _) | StmtKind::Fence(o, _) => vec![o],
            StmtKind::CopyMemory { to: a, from: b, count: c, .. } | StmtKind::FillMemory { to: a, byte: b, count: c, .. } | StmtKind::AtomicStore(a, b, c) => vec![a, b, c],
            StmtKind::Asm(a) => a.operands.iter().filter_map(|o| o.input.as_ref()).collect(),
            StmtKind::End(_) | StmtKind::Open(..) | StmtKind::Watch(..) | StmtKind::SpinHint => Vec::new(),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Proj {
    /// Behind a borrow, a pointer or a `Box`.
    Deref,
    Field(u32),
    /// The payload of a variant, whose fields come next.
    Variant(u32),
    /// An element of an array, or of what a view shows. The bounds have been checked.
    Index(Local),
}

/// A local, or a part of what it holds or leads to. Each step has the type it arrives at.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Place {
    pub local: Local,
    pub steps: Vec<(Proj, Ty)>,
}

impl Place {
    pub fn of(local: Local) -> Place {
        Place { local, steps: Vec::new() }
    }
    pub fn then(&self, p: Proj, ty: Ty) -> Place {
        let mut out = self.clone();
        out.steps.push((p, ty));
        out
    }
    pub fn ty(&self, m: &Mir) -> Ty {
        self.steps.last().map_or(m.locals[self.local as usize].ty, |s| s.1)
    }
    /// The type before the last `n` steps.
    pub fn ty_before(&self, m: &Mir, n: usize) -> Ty {
        let k = self.steps.len() - n;
        if k == 0 { m.locals[self.local as usize].ty } else { self.steps[k - 1].1 }
    }
}

#[derive(Clone, Debug)]
pub enum Operand {
    Copy(Place),
    Move(Place),
    Const(Constant, Ty),
}

#[derive(Clone, Debug)]
pub enum Constant {
    /// An integer, `char` or `bool`, extended to 128 bits.
    Int(u128),
    Float(f64),
    Str(Rc<str>),
    Bytes(Rc<[u8]>),
    /// The address of a function.
    Fn(Instance),
    /// The address of a static.
    Static(DefId),
    /// A variant of an enum whose variants have no parts, by its position.
    Variant(u32),
    /// The value of a constant generic parameter, in a function that is looked at before its
    /// arguments are known.
    Unknown,
}

#[derive(Clone, Debug)]
pub enum Rvalue {
    Use(Operand),
    /// `&` or `&mut` of a place.
    Ref(bool, Place),
    /// An exclusive view for the time of a call; the place keeps its own (MEM-15).
    Reborrow(Place),
    /// A raw pointer to a place.
    Address(Place),
    /// Calculates modulo 2^N, or on floats, or compares. A shift amount is less than the width, and a
    /// divisor is not zero.
    Binary(BinOp, Operand, Operand),
    /// The same, and traps where TYP-6 says so.
    Checked(BinOp, Operand, Operand),
    Neg(Operand),
    /// Traps for the smallest value.
    CheckedNeg(Operand),
    Not(Operand),
    /// From the operand's type to the place's type.
    Convert(Convert, Operand),
    /// An operation that processors have.
    Math(Op, Operand),
    /// The parts of a tuple, a struct, a closure or a variant, with their positions.
    New(u32, Vec<(u32, Operand)>),
    Array(Vec<Operand>),
    Repeat(Operand, u64),
    /// An array of so many values of a constant. Each is a value of its own, also if its type is not
    /// `Copy`.
    Constants(Instance, u64),
    /// The position of the variant that a place holds, as a `u32`.
    Variant(Place),
    /// A view made of a pointer and a length.
    View(Operand, Operand),
    ViewPtr(Operand),
    ViewLen(Operand),
    /// A pointer or a borrow together with the methods of its type.
    Dyn(Operand, TraitRef),
    /// The size and the alignment behind a pointer that may be a trait object.
    SizeOf(Operand),
    AlignOf(Operand),
    /// A borrow of something that can be called, as `&fn(..)`; the type is what is borrowed.
    Callable(Operand, Ty),
    Offset(Operand, Operand),
    /// Atomic operations read and write behind a pointer at once. Their last operand is the order.
    AtomicLoad(Operand, Operand),
    /// The value before.
    Atomic(AtomicOp, Operand, Operand, Operand),
    /// Behind the first operand, puts the third in place of the second if it is there, and gives the
    /// value before. The last two are the orders of success and of failure.
    AtomicExchangeIf(Box<[Operand; 5]>),
    /// Reads behind a pointer exactly once, as it stands here (HW-1).
    VolatileLoad(Operand),
    /// Whether the processor that the program runs on has something. The interpreter has nothing.
    HasFeature(&'static opoka_target::Feature),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AtomicOp {
    Swap,
    Add,
    Sub,
    And,
    Or,
    Xor,
    Min,
    Max,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Convert {
    /// Between integers, `char` and `bool`: the low bits, extended as the source type does.
    Int,
    IntToFloat,
    /// Toward zero, clamped; NaN gives 0.
    FloatToInt,
    Float,
    /// The same bits as another type of the same size: pointers, and floats as integers.
    Bits,
}

#[derive(Clone, Debug)]
pub enum Term {
    Goto(Bb),
    /// By the value of an integer.
    Switch(Operand, Vec<(u128, Bb)>, Bb),
    Call(Box<Call>),
    /// Destroys what the place holds, if it holds something. After [`crate::elaborate`], it does.
    Drop(Place, Bb),
    Return,
    /// Returns through the failure channel, with the error in its local.
    Fail,
    Trap(Trap),
    Unreachable,
}

#[derive(Clone, Debug)]
pub struct Call {
    pub callee: Callee,
    pub args: Vec<Operand>,
    pub dest: Place,
    /// `None` after a call that does not return.
    pub next: Option<Bb>,
    /// Where the error goes, and what runs then.
    pub fail: Option<(Place, Bb)>,
}

#[derive(Clone, Debug)]
pub enum Callee {
    Direct(Instance),
    /// A function of an `extern "c"` block, or a constant function of the runtime.
    Foreign(DefId),
    /// The method at this position in the table of the first argument, a trait object.
    Virtual(u32, Box<FnTy>),
    Pointer(Operand, Box<FnTy>),
    /// Through a borrowed closure.
    Callable(Operand, Box<FnTy>),
    /// In a function whose generic arguments are not known: a trait's method with the arguments of the
    /// trait and its own, or a value that a bound allows to be called.
    Abstract(Option<(DefId, Vec<Arg>)>, Box<FnTy>),
}

/// Why a program stops.
#[derive(Clone, Debug)]
pub enum Trap {
    Overflow(BinOp),
    NegateOverflow,
    DivideByZero,
    ShiftTooFar,
    Index,
    Slice,
    CharBoundary,
    Assert,
    /// `trap(message)`
    Message(Operand),
    Hole(Option<String>),
    Requires(String),
    Ensures(String),
    /// A layout or an allocation larger than memory.
    TooLarge,
}

impl Trap {
    /// The first line of the report, and whether a message follows.
    pub fn text(&self) -> String {
        match self {
            Trap::Overflow(BinOp::Div | BinOp::Rem) => "division overflows".into(),
            Trap::Overflow(op) => {
                let what = match op {
                    BinOp::Add => "addition",
                    BinOp::Sub => "subtraction",
                    BinOp::Mul => "multiplication",
                    _ => "calculation",
                };
                format!("{what} overflows")
            }
            Trap::NegateOverflow => "negation overflows".into(),
            Trap::DivideByZero => "division by zero".into(),
            Trap::ShiftTooFar => "shift by more than the width allows".into(),
            Trap::Index => "index out of bounds".into(),
            Trap::Slice => "slice out of bounds".into(),
            Trap::CharBoundary => "slice through a character".into(),
            Trap::Assert => "assertion failed".into(),
            Trap::Message(_) => String::new(),
            Trap::Hole(None) => "hole reached".into(),
            Trap::Hole(Some(note)) => format!("hole reached: {note}"),
            Trap::Requires(text) => format!("requires does not hold: {text}"),
            Trap::Ensures(text) => format!("ensures does not hold: {text}"),
            Trap::TooLarge => "too large".into(),
        }
    }
}

impl Term {
    pub fn successors(&self) -> Vec<Bb> {
        match self {
            Term::Goto(b) | Term::Drop(_, b) => vec![*b],
            Term::Switch(_, cases, other) => cases.iter().map(|c| c.1).chain([*other]).collect(),
            Term::Call(c) => c.next.into_iter().chain(c.fail.as_ref().map(|f| f.1)).collect(),
            Term::Return | Term::Fail | Term::Trap(_) | Term::Unreachable => Vec::new(),
        }
    }
    pub fn successors_mut(&mut self) -> Vec<&mut Bb> {
        match self {
            Term::Goto(b) | Term::Drop(_, b) => vec![b],
            Term::Switch(_, cases, other) => cases.iter_mut().map(|c| &mut c.1).chain([other]).collect(),
            Term::Call(c) => c.next.iter_mut().chain(c.fail.as_mut().map(|f| &mut f.1)).collect(),
            Term::Return | Term::Fail | Term::Trap(_) | Term::Unreachable => Vec::new(),
        }
    }
}

impl Mir {
    /// Removes blocks that nothing leads to, and joins a block to the only one that leads to it.
    pub fn simplify(&mut self) {
        let n = self.blocks.len();
        let mut preds = vec![0u32; n];
        let mut seen = vec![false; n];
        let mut stack = vec![0 as Bb];
        seen[0] = true;
        preds[0] = 1;
        while let Some(b) = stack.pop() {
            for s in self.blocks[b as usize].term.successors() {
                preds[s as usize] += 1;
                if !std::mem::replace(&mut seen[s as usize], true) {
                    stack.push(s);
                }
            }
        }
        for b in 0..n {
            while seen[b] {
                let Term::Goto(next) = self.blocks[b].term else { break };
                if preds[next as usize] != 1 || next as usize == b {
                    break;
                }
                let taken = std::mem::replace(&mut self.blocks[next as usize], Block::new(Term::Unreachable, Pos::default()));
                seen[next as usize] = false;
                self.blocks[b].stmts.extend(taken.stmts);
                self.blocks[b].term = taken.term;
            }
        }
        let mut number = vec![0; n];
        let mut count = 0;
        for b in 0..n {
            if seen[b] {
                number[b] = count;
                count += 1;
            }
        }
        let mut keep = seen.iter();
        self.blocks.retain(|_| *keep.next().expect("one for each block"));
        for b in &mut self.blocks {
            for s in b.term.successors_mut() {
                *s = number[*s as usize];
            }
        }
    }

    /// The places that a statement or the end of a block reads, with whether it moves them.
    pub fn reads(r: &Rvalue) -> Vec<&Operand> {
        match r {
            Rvalue::Use(a) | Rvalue::Neg(a) | Rvalue::CheckedNeg(a) | Rvalue::Not(a) | Rvalue::Convert(_, a) | Rvalue::Math(_, a) => vec![a],
            Rvalue::Repeat(a, _) | Rvalue::ViewPtr(a) | Rvalue::ViewLen(a) | Rvalue::Dyn(a, _) | Rvalue::SizeOf(a) | Rvalue::AlignOf(a) => vec![a],
            Rvalue::Callable(a, _) | Rvalue::VolatileLoad(a) => vec![a],
            Rvalue::Binary(_, a, b) | Rvalue::Checked(_, a, b) | Rvalue::View(a, b) | Rvalue::Offset(a, b) | Rvalue::AtomicLoad(a, b) => vec![a, b],
            Rvalue::Atomic(_, a, b, c) => vec![a, b, c],
            Rvalue::AtomicExchangeIf(list) => list.iter().collect(),
            Rvalue::New(_, parts) => parts.iter().map(|p| &p.1).collect(),
            Rvalue::Array(parts) => parts.iter().collect(),
            Rvalue::Ref(..) | Rvalue::Reborrow(_) | Rvalue::Address(_) | Rvalue::Variant(_) | Rvalue::Constants(..) | Rvalue::HasFeature(_) => Vec::new(),
        }
    }
}
