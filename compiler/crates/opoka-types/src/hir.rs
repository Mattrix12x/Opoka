//! The typed program. Every name is resolved, every type is known, and what the source leaves
//! implicit is written out: borrowed receivers, dereferences and coercions (TYP-3, TYP-48).

use crate::cx::CallKind;
use crate::ty::{Arg, Const, DefId, Effects, FnTy, Int, TraitRef, Ty};
pub use opoka_lir::AsmOptions;
use opoka_tree::Span;
use std::rc::Rc;

pub type LocalId = u32;
pub type LoopId = u32;

/// Whether control can reach the end of a block.
pub fn completes(b: &Block) -> bool {
    b.stmts.iter().all(|s| match &s.kind {
        StmtKind::Return(_) | StmtKind::Fail(_) | StmtKind::Break(_) | StmtKind::Continue(_) => false,
        StmtKind::Let(_, e) | StmtKind::Assign(_, e) | StmtKind::AssignOp(_, _, e) | StmtKind::Expr(e) => !e.never,
        StmtKind::If(c, a, b) => !c.never && (completes(a) || b.as_ref().is_none_or(completes)),
        StmtKind::Match(m) => {
            let ends = |a: &Arm| match &a.body {
                ArmBody::Expr(e) => !e.never,
                ArmBody::Block(b) => completes(b),
            };
            !m.scrutinee.never && m.arms.iter().any(ends)
        }
        StmtKind::Loop(_, _, breaks) => *breaks,
        StmtKind::Block(b) => completes(b),
        StmtKind::Declare(..) | StmtKind::While(..) | StmtKind::For(_) | StmtKind::Defer(_) => true,
        StmtKind::Asm(a) => !a.options.no_return,
    })
}

#[derive(Clone, Debug)]
pub struct Local {
    pub name: String,
    pub ty: Ty,
    /// Declared with `var`.
    pub mutable: bool,
    /// Something needs it to be mutable.
    pub changed: std::cell::Cell<bool>,
    pub span: Span,
}

/// A function or closure body, or the value of a constant.
#[derive(Clone, Debug)]
pub struct Body {
    pub locals: Vec<Local>,
    /// The first locals: the parameters, and in a closure the captures before them.
    pub params: usize,
    pub captures: usize,
    pub ret: Ty,
    pub fails: Option<Ty>,
    pub requires: Vec<(Expr, String)>,
    pub ensures: Vec<(Expr, String)>,
    /// The effects of what it does, whatever it declares.
    pub used: Effects,
    /// The values that `old(..)` keeps from the entry, with the locals that hold them.
    pub old: Vec<(LocalId, Expr)>,
    /// What `result` is called in `ensures`.
    pub result: Option<LocalId>,
    pub block: Block,
}

#[derive(Clone, Debug, Default)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum StmtKind {
    Let(Pat, Expr),
    /// `var x: T;`
    Declare(LocalId, Ty),
    Assign(Expr, Expr),
    AssignOp(BinOp, Expr, Expr),
    Expr(Expr),
    If(Expr, Block, Option<Block>),
    Match(Box<Match>),
    While(LoopId, Expr, Block),
    /// With whether some `break` leaves it.
    Loop(LoopId, Block, bool),
    For(Box<For>),
    Return(Option<Expr>),
    Fail(Expr),
    Break(LoopId),
    Continue(LoopId),
    Defer(Block),
    Block(Block),
    Asm(Box<Asm>),
}

/// `asm("..", operands)` (SYN-25). Its operands fit their registers.
#[derive(Clone, Debug)]
pub struct Asm {
    pub template: Rc<str>,
    pub operands: Vec<AsmOperand>,
    pub options: AsmOptions,
}

#[derive(Clone, Debug)]
pub struct AsmOperand {
    pub register: Register,
    pub flow: AsmFlow,
}

/// How an operand gets into the template.
#[derive(Clone, PartialEq, Debug)]
pub enum Register {
    /// In any register of a class, such as `reg`.
    Class(String),
    Named(String),
    /// In none: it is the name of a function or a static, as the linker knows it. That is `in(sym) NAME`.
    Symbol,
}

#[derive(Clone, Debug)]
pub enum AsmFlow {
    In(Expr),
    /// A place that gets a value, or none if the register is only overwritten. The flag says that all
    /// inputs have been read by then.
    Out(Option<Expr>, bool),
    /// A place whose value goes in, and that gets a new one.
    InOut(Expr),
}

impl Asm {
    pub fn exprs(&self) -> impl Iterator<Item = &Expr> {
        self.operands.iter().filter_map(|o| match &o.flow {
            AsmFlow::In(e) | AsmFlow::InOut(e) => Some(e),
            AsmFlow::Out(e, _) => e.as_ref(),
        })
    }
}

#[derive(Clone, Debug)]
pub struct For {
    pub id: LoopId,
    pub over: Over,
    pub pat: Pat,
    pub iter: Expr,
    pub body: Block,
}

/// What a loop goes over (TYP-51).
#[derive(Clone, Debug)]
pub enum Over {
    Range(Int),
    Span(Ty),
    SpanMut(Ty),
    /// An iterator, or a borrow of one, with the implementation's `next`.
    Iterator { next: Callee, item: Ty, borrowed: bool },
}

#[derive(Clone, Debug)]
pub struct Match {
    pub scrutinee: Expr,
    pub arms: Vec<Arm>,
}

#[derive(Clone, Debug)]
pub struct Arm {
    pub pat: Pat,
    pub guard: Option<Expr>,
    /// An arm that is an expression gives the value; an arm that is a block gives none.
    pub body: ArmBody,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub enum ArmBody {
    Expr(Expr),
    Block(Block),
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub kind: Box<ExprKind>,
    pub ty: Ty,
    pub span: Span,
    /// Its evaluation never finishes: it is of type `never`, or was before a coercion (TYP-3).
    pub never: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    And,
    Or,
    Xor,
    Shl,
    Shr,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Debug)]
pub enum ExprKind {
    /// What follows a problem that has been reported.
    Error,
    /// An integer, a character or a `bool`, extended to 128 bits.
    Int(u128),
    Float(f64),
    Str(Rc<str>),
    Bytes(Rc<[u8]>),
    /// The value of a constant generic parameter.
    ConstParam(Const),
    Local(LocalId),
    Const(DefId, Vec<Arg>),
    Static(DefId),
    /// A function as a value.
    Fn(DefId, Vec<Arg>),
    Field(Expr, u32),
    /// `a[i]`: an element of an array or a view.
    Index(Expr, Expr),
    /// `v[a..b]`: a part of a view.
    Slice(Expr, Expr),
    Deref(Expr),
    Ref(bool, Expr),
    /// The exclusive borrow of a method's receiver, which takes effect when the call starts (MEM-16).
    Receiver(Expr),
    Neg(Expr),
    Not(Expr),
    /// On numbers, and `==` and `!=` also on `bool` and `char`.
    Binary(BinOp, Expr, Expr),
    /// `and` and `or`
    Logic(bool, Expr, Expr),
    Range { lo: Expr, hi: Expr, inclusive: bool },
    Cond(Expr, Expr, Expr),
    /// With the type of the error, if the call can fail.
    Call(Callee, Vec<Expr>, Option<Ty>),
    /// `try e`: failures of calls in `e` leave the function.
    Try(Expr),
    /// `e catch x => ..`
    Catch(Expr, Option<LocalId>, Handler),
    OrElse(Expr, Handler),
    Tuple(Vec<Expr>),
    Array(Vec<Expr>),
    Repeat(Expr, Const),
    /// A struct, or a variant of an enum, with its fields in the order in which they are written.
    New(DefId, u32, Vec<Arg>, Vec<(u32, Expr)>),
    Closure(u32, Vec<Arg>, Vec<Expr>),
    /// An f-string: text, and operands with their `Format` implementations.
    Format(Vec<Piece>),
    /// A value `match`.
    Match(Box<Match>),
    /// A jump, of type `never`.
    Jump(Box<Stmt>),
    Todo(Option<String>),
    /// Unsizing, and other changes of representation (TYP-3).
    Coerce(Coercion, Expr),
}

#[derive(Clone, Debug)]
pub enum Handler {
    Expr(Expr),
    Block(Block),
}

#[derive(Clone, Debug)]
pub enum Piece {
    Text(String),
    /// A borrow of the operand, its implementation of `Format`, and the text after `:`.
    Value(Expr, TraitRef, String),
}

#[derive(Clone, Debug)]
pub enum Coercion {
    /// `&mut T` to `&T`, `static T` to `T`, or fewer effects: the same bits.
    Same,
    /// An exclusive borrow or view that the callee uses during a call: the place that holds it
    /// keeps it (MEM-15).
    Reborrow,
    /// A borrow or a box of a value whose type implements the trait.
    Dyn(TraitRef),
    /// A borrow of a closure, or of a function pointer, to `&fn(..)`.
    Callable,
    /// A closure that captures nothing, or a closure's code, to `fn(..)`.
    Pointer,
    /// How far to shift, in the type of what is shifted. A number that is too large stays so.
    Count,
}

#[derive(Clone, Debug)]
pub enum Callee {
    Fn(DefId, Vec<Arg>),
    /// A method of a trait, on a type for which the implementation is chosen when it is known.
    Method(TraitRef, DefId, Vec<Arg>),
    /// A value that is called through a shared borrow of it, an exclusive one, or by value.
    /// Function pointers and borrowed closures are always given by value.
    Value(CallKind, Expr, Box<FnTy>),
    /// An operation that the compiler provides, on the types given.
    Op(Op, Vec<Ty>),
    Trap,
    Assert,
}

/// Operations that the compiler provides as methods and associated functions (TYP-7, TYP-43).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Op {
    Wrapping(BinOp),
    Checked(BinOp),
    Saturating(BinOp),
    Overflowing(BinOp),
    WrappingNeg,
    CheckedNeg,
    OverflowingNeg,
    Abs,
    UnsignedAbs,
    CountOnes,
    LeadingZeros,
    TrailingZeros,
    RotateLeft,
    RotateRight,
    Min,
    Max,
    Pow,
    CheckedPow,
    WrappingPow,
    DivFloor,
    RemFloor,
    /// `T.from(x)` and the other conversions: the types are the source and the target.
    From,
    TryFrom,
    Truncate,
    Saturate,
    TryTruncate,
    RoundFrom,
    Sqrt,
    Floor,
    Ceil,
    Round,
    Trunc,
    IsNan,
    IsInfinite,
    ToBits,
    FromBits,
    /// `a.span()`, `a.span_mut()` and `a.len()` on an array.
    ArraySpan,
    ArraySpanMut,
    ArrayLen,
}

#[derive(Clone, Debug)]
pub struct Pat {
    pub kind: PatKind,
    pub ty: Ty,
    pub span: Span,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Moves or copies the matched part.
    Value,
    Ref,
    RefMut,
}

#[derive(Clone, Debug)]
pub enum PatKind {
    Error,
    Wild,
    Bind(LocalId, Mode),
    /// Looks behind a borrow.
    Deref(Box<Pat>),
    /// A struct (variant 0) or a variant, with patterns for some of its fields.
    Variant(DefId, u32, Vec<(u32, Pat)>),
    Tuple(Vec<Pat>),
    /// An integer, `char` or `bool`.
    Int(u128),
    Str(Rc<str>),
    /// Inclusive.
    Range(u128, u128),
    Or(Vec<Pat>),
}

/// Calls `f` for every expression of a body, the outer ones first.
pub fn walk(body: &Body, f: &mut dyn FnMut(&Expr)) {
    let contracts = body.requires.iter().chain(&body.ensures).map(|c| &c.0);
    contracts.chain(body.old.iter().map(|o| &o.1)).for_each(|e| walk_expr(e, f));
    walk_block(&body.block, f);
}

pub fn walk_block(b: &Block, f: &mut dyn FnMut(&Expr)) {
    b.stmts.iter().for_each(|s| walk_stmt(s, f));
}

fn walk_stmt(s: &Stmt, f: &mut dyn FnMut(&Expr)) {
    match &s.kind {
        StmtKind::Let(_, e) | StmtKind::Expr(e) | StmtKind::Fail(e) | StmtKind::Return(Some(e)) => walk_expr(e, f),
        StmtKind::Assign(a, b) | StmtKind::AssignOp(_, a, b) => {
            walk_expr(a, f);
            walk_expr(b, f);
        }
        StmtKind::If(c, a, b) => {
            walk_expr(c, f);
            walk_block(a, f);
            b.iter().for_each(|b| walk_block(b, f));
        }
        StmtKind::Match(m) => walk_match(m, f),
        StmtKind::While(_, c, b) => {
            walk_expr(c, f);
            walk_block(b, f);
        }
        StmtKind::For(x) => {
            walk_expr(&x.iter, f);
            walk_block(&x.body, f);
        }
        StmtKind::Loop(_, b, _) | StmtKind::Defer(b) | StmtKind::Block(b) => walk_block(b, f),
        StmtKind::Declare(..) | StmtKind::Return(None) | StmtKind::Break(_) | StmtKind::Continue(_) => {}
        StmtKind::Asm(a) => a.exprs().for_each(|e| walk_expr(e, f)),
    }
}

fn walk_match(m: &Match, f: &mut dyn FnMut(&Expr)) {
    walk_expr(&m.scrutinee, f);
    for a in &m.arms {
        a.guard.iter().for_each(|g| walk_expr(g, f));
        match &a.body {
            ArmBody::Expr(e) => walk_expr(e, f),
            ArmBody::Block(b) => walk_block(b, f),
        }
    }
}

pub fn walk_expr(e: &Expr, f: &mut dyn FnMut(&Expr)) {
    f(e);
    let mut all = |list: &[&Expr]| list.iter().for_each(|x| walk_expr(x, f));
    match &*e.kind {
        ExprKind::Error | ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) | ExprKind::Bytes(_) | ExprKind::ConstParam(_) => {}
        ExprKind::Local(_) | ExprKind::Const(..) | ExprKind::Static(_) | ExprKind::Fn(..) | ExprKind::Todo(_) => {}
        ExprKind::Field(a, _) | ExprKind::Deref(a) | ExprKind::Ref(_, a) | ExprKind::Receiver(a) | ExprKind::Neg(a) | ExprKind::Not(a) => all(&[a]),
        ExprKind::Try(a) | ExprKind::Repeat(a, _) | ExprKind::Coerce(_, a) => all(&[a]),
        ExprKind::Index(a, b) | ExprKind::Slice(a, b) | ExprKind::Binary(_, a, b) | ExprKind::Logic(_, a, b) => all(&[a, b]),
        ExprKind::Range { lo, hi, .. } => all(&[lo, hi]),
        ExprKind::Cond(a, b, c) => all(&[a, b, c]),
        ExprKind::Call(callee, args, _) => {
            if let Callee::Value(_, x, _) = callee {
                all(&[x]);
            }
            args.iter().for_each(|x| walk_expr(x, f));
        }
        ExprKind::Catch(a, _, h) | ExprKind::OrElse(a, h) => {
            all(&[a]);
            match h {
                Handler::Expr(e) => walk_expr(e, f),
                Handler::Block(b) => walk_block(b, f),
            }
        }
        ExprKind::Tuple(x) | ExprKind::Array(x) | ExprKind::Closure(_, _, x) => x.iter().for_each(|x| walk_expr(x, f)),
        ExprKind::New(_, _, _, x) => x.iter().for_each(|x| walk_expr(&x.1, f)),
        ExprKind::Format(p) => p.iter().for_each(|p| {
            if let Piece::Value(x, ..) = p {
                walk_expr(x, f);
            }
        }),
        ExprKind::Match(m) => walk_match(m, f),
        ExprKind::Jump(s) => walk_stmt(s, f),
    }
}

/// How an operand of an f-string is to be written (`core.fmt`).
pub struct Spec {
    pub fill: char,
    pub align: u8,
    pub plus: bool,
    pub zeros: bool,
    pub width: u32,
    pub precision: u32,
    pub base: u8,
    pub upper: bool,
}

impl Spec {
    pub fn parse(text: &str) -> Option<Spec> {
        let mut s = Spec { fill: ' ', align: 0, plus: false, zeros: false, width: 0, precision: u32::MAX, base: 10, upper: false };
        let mut rest: Vec<char> = text.trim_start_matches(':').chars().rev().collect();
        let side = |c: Option<&char>| "<>^".find(*c?).map(|i| i as u8 + 1);
        let second = rest.len().checked_sub(2).and_then(|i| rest.get(i));
        if let Some(a) = side(second) {
            s.fill = rest.pop()?;
            s.align = a;
            rest.pop();
        } else if let Some(a) = side(rest.last()) {
            s.align = a;
            rest.pop();
        }
        s.plus = rest.pop_if(|c| *c == '+').is_some();
        s.zeros = rest.pop_if(|c| *c == '0').is_some();
        let number = |rest: &mut Vec<char>| {
            let mut n: Option<u32> = None;
            while let Some(d) = rest.last().and_then(|c| c.to_digit(10)) {
                rest.pop();
                n = Some(n.unwrap_or(0).checked_mul(10)?.checked_add(d)?);
            }
            n
        };
        s.width = number(&mut rest).unwrap_or(0);
        if rest.pop_if(|c| *c == '.').is_some() {
            s.precision = number(&mut rest)?;
        }
        match rest.pop() {
            None => {}
            Some('x') => s.base = 16,
            Some('X') => (s.base, s.upper) = (16, true),
            Some('o') => s.base = 8,
            Some('b') => s.base = 2,
            Some(_) => return None,
        }
        (rest.is_empty() && s.width <= 65_535 && (s.precision <= 1000 || s.precision == u32::MAX)).then_some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specs_are_read() {
        let s = Spec::parse(":*^+012.3x").unwrap();
        assert_eq!((s.fill, s.align, s.plus, s.zeros, s.width, s.precision, s.base), ('*', 3, true, true, 12, 3, 16));
        let s = Spec::parse("04x").unwrap();
        assert_eq!((s.zeros, s.width, s.base, s.align), (true, 4, 16, 0));
        assert_eq!(Spec::parse(".2").unwrap().precision, 2);
        assert!(Spec::parse("5q").is_none() && Spec::parse("x5").is_none() && Spec::parse("").is_some());
    }
}
