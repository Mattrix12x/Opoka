//! Graphs as text, in both directions: what [`Names::write`] writes, [`Names::read`] reads back as the
//! same graph. Names are full paths. If several declarations have one path, `'2` stands for the second.
//!
//! `docs/IR.md` describes the form.

use crate::layout::Layouts;
use crate::mir::*;
use crate::tasks::TASKS;
use opoka_lir::lex::{error, Cursor, ParseError, Parsed, Quoted, Token};
use opoka_types::cx::{Cx, DefKind};
use opoka_types::hir::Op;
use opoka_types::ty::{self, Arg, Const, DefId, Effects, FnTy, Int, TraitRef, Ty, TyKind};
use rustc_hash::FxHashMap as HashMap;
use std::fmt::Write;
use std::rc::Rc;

/// The names of everything that a program declares.
pub struct Names<'l, 'p, 'a> {
    layouts: &'l Layouts<'p, 'a>,
    cx: &'p Cx<'a>,
    names: Vec<String>,
    defs: HashMap<String, DefId>,
}

const EFFECTS: [(&str, u8); 5] = [("alloc", ty::ALLOC), ("block", ty::BLOCK), ("io", ty::IO), ("suspend", ty::SUSPEND), ("trap", ty::TRAP)];

const OPERATORS: [(&str, BinOp); 16] = [
    ("add", BinOp::Add), ("sub", BinOp::Sub), ("mul", BinOp::Mul), ("div", BinOp::Div), ("rem", BinOp::Rem), ("and", BinOp::And), ("or", BinOp::Or), ("xor", BinOp::Xor),
    ("shl", BinOp::Shl), ("shr", BinOp::Shr), ("eq", BinOp::Eq), ("ne", BinOp::Ne), ("lt", BinOp::Lt), ("le", BinOp::Le), ("gt", BinOp::Gt), ("ge", BinOp::Ge),
];
const MATH: [(&str, Op); 9] = [
    ("abs", Op::Abs), ("sqrt", Op::Sqrt), ("floor", Op::Floor), ("ceil", Op::Ceil), ("trunc", Op::Trunc), ("round", Op::Round), ("count.ones", Op::CountOnes),
    ("leading.zeros", Op::LeadingZeros), ("trailing.zeros", Op::TrailingZeros),
];
const CONVERSIONS: [(&str, Convert); 5] = [("int", Convert::Int), ("int.to.float", Convert::IntToFloat), ("float.to.int", Convert::FloatToInt), ("float", Convert::Float), ("bits", Convert::Bits)];
const UPDATES: [(&str, AtomicOp); 8] = [
    ("swap", AtomicOp::Swap), ("add", AtomicOp::Add), ("sub", AtomicOp::Sub), ("and", AtomicOp::And), ("or", AtomicOp::Or), ("xor", AtomicOp::Xor), ("min", AtomicOp::Min), ("max", AtomicOp::Max),
];
/// The traps that need nothing more to be said.
fn trap_named(w: &str) -> Option<Trap> {
    Some(match w {
        "negate" => Trap::NegateOverflow,
        "divide.by.zero" => Trap::DivideByZero,
        "shift.too.far" => Trap::ShiftTooFar,
        "index" => Trap::Index,
        "slice" => Trap::Slice,
        "char.boundary" => Trap::CharBoundary,
        "assert" => Trap::Assert,
        "too.large" => Trap::TooLarge,
        _ => return None,
    })
}

/// The word for something in one of the tables above.
fn word<T: PartialEq>(table: &[(&'static str, T)], x: &T) -> &'static str {
    table.iter().find(|e| e.1 == *x).map_or("?", |e| e.0)
}
fn trap_word(t: &Trap) -> &'static str {
    match t {
        Trap::NegateOverflow => "negate",
        Trap::DivideByZero => "divide.by.zero",
        Trap::ShiftTooFar => "shift.too.far",
        Trap::Index => "index",
        Trap::Slice => "slice",
        Trap::CharBoundary => "char.boundary",
        Trap::Assert => "assert",
        Trap::TooLarge => "too.large",
        _ => "?",
    }
}
fn quoted(s: &str) -> String {
    Quoted(s.as_bytes()).to_string()
}
/// A name as it stands in a text: in quotes if it has characters that names usually do not have.
fn bare(name: &str) -> String {
    let plain = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.');
    if plain { name.to_string() } else { quoted(name) }
}

impl<'l, 'p, 'a> Names<'l, 'p, 'a> {
    pub fn new(layouts: &'l Layouts<'p, 'a>) -> Names<'l, 'p, 'a> {
        let cx = layouts.cx;
        let (mut names, mut defs, mut count) = (Vec::new(), HashMap::default(), HashMap::<String, u32>::default());
        for d in cx.all() {
            let path = if cx.def(d).kind == DefKind::Impl { format!("impl.{}", d.0) } else { cx.path(d) };
            let n = count.entry(path.clone()).or_default();
            *n += 1;
            let name = if *n == 1 { path } else { format!("{path}'{n}") };
            defs.insert(name.clone(), d);
            names.push(name);
        }
        Names { layouts, cx, names, defs }
    }

    fn def(&self, d: DefId) -> String {
        bare(&self.names[d.0 as usize])
    }

    // ---- writing ----

    pub fn ty(&self, t: Ty) -> String {
        use TyKind as T;
        let one = |name: &str, e: &Ty| format!("{name}[{}]", self.ty(*e));
        match &*self.cx.types.kind(t) {
            T::Error => "error".into(),
            T::Never => "never".into(),
            T::Bool => "bool".into(),
            T::Char => "char".into(),
            T::Int(i) => i.to_string(),
            T::Float(n) => format!("f{n}"),
            T::Str => "str".into(),
            T::Tuple(e) => format!("({}{})", self.types(e), if e.len() == 1 { "," } else { "" }),
            T::Array(e, n) => format!("[{}; {}]", self.ty(*e), constant(n)),
            T::Span(e) => one("Span", e),
            T::SpanMut(e) => one("SpanMut", e),
            T::Ptr(e) => one("Ptr", e),
            T::PtrMut(e) => one("PtrMut", e),
            T::Ref(e) => format!("&{}", self.ty(*e)),
            T::RefMut(e) => format!("&mut {}", self.ty(*e)),
            T::Static(e) => format!("static {}", self.ty(*e)),
            T::Adt(d, args) => format!("{}{}", self.def(*d), self.args(args)),
            T::Fn(x) => format!("fn{}", self.signature(x)),
            T::Callable(x) => format!("callable{}", self.signature(x)),
            T::Closure(c, args) => format!("closure {}{}", self.closure(*c), self.args(args)),
            T::Dyn(r) => format!("dyn {}", self.trait_ref(r)),
            T::Param(i, n) => format!("param {i} {n}"),
            T::Proj(r, n) => format!("item {n} of {}", self.trait_ref(r)),
        }
    }
    fn types(&self, list: &[Ty]) -> String {
        list.iter().map(|t| self.ty(*t)).collect::<Vec<_>>().join(", ")
    }
    fn trait_ref(&self, r: &TraitRef) -> String {
        format!("{}{}", self.def(r.def), self.args(&r.args))
    }
    fn args(&self, args: &[Arg]) -> String {
        let one = |a: &Arg| match a {
            Arg::Ty(t) => self.ty(*t),
            Arg::Const(c) => format!("const {}", constant(c)),
            Arg::Effects(e) => format!("effects {}", self.effects(e)),
        };
        if args.is_empty() { String::new() } else { format!("[{}]", args.iter().map(one).collect::<Vec<_>>().join(", ")) }
    }
    fn effects(&self, e: &Effects) -> String {
        let known = EFFECTS.iter().filter(|x| e.known & x.1 != 0).map(|x| x.0.to_string());
        let params = e.params.iter().map(|(i, n)| format!("param {i} {n}"));
        format!("[{}]", known.chain(params).chain(e.of.iter().map(|(t, n)| format!("of {n} {}", self.ty(*t)))).collect::<Vec<_>>().join(", "))
    }
    fn signature(&self, x: &FnTy) -> String {
        let fails = x.fails.map_or(String::new(), |t| format!(" fails {}", self.ty(t)));
        format!("{}({}){fails} effects {} -> {}", if x.c { " c " } else { "" }, self.types(&x.params), self.effects(&x.effects), self.ty(x.ret))
    }
    /// A closure by the function around it and its number there.
    fn closure(&self, c: u32) -> String {
        let all = self.cx.closures.borrow();
        let owner = all[c as usize].owner;
        let k = all[..c as usize].iter().filter(|x| x.owner == owner).count();
        format!("{} {k}", self.def(owner))
    }
    fn instance(&self, i: &Instance) -> String {
        match i {
            Instance::Fn(d, args) => format!("{}{}", self.def(*d), self.args(args)),
            Instance::Value(d, args) => format!("value {}{}", self.def(*d), self.args(args)),
            Instance::Closure(c, args) => format!("closure {}{}", self.closure(*c), self.args(args)),
            Instance::Bare(c, args) => format!("bare {}{}", self.closure(*c), self.args(args)),
            Instance::Drop(t) => format!("drop {}", self.ty(*t)),
            Instance::Call(t) => format!("call {}", self.ty(*t)),
            Instance::Provided(d, t, args) => format!("provided {}{} for {}", self.def(*d), self.args(args), self.ty(*t)),
            Instance::Task(t, i) => format!("task {} {}", TASKS.iter().find(|x| x.0 == *t).expect("each has a name").1, self.instance(i)),
        }
    }

    /// The type that a step arrives at, if nothing else is said.
    fn step(&self, ty: Ty, variant: u32, p: &Proj) -> Option<Ty> {
        let types = &self.cx.types;
        let k = types.kind(types.plain(ty));
        Some(match p {
            Proj::Deref => match &*k {
                TyKind::Ref(e) | TyKind::RefMut(e) | TyKind::Ptr(e) | TyKind::PtrMut(e) => *e,
                TyKind::Adt(_, args) => args.first()?.ty()?,
                _ => return None,
            },
            Proj::Variant(_) => ty,
            Proj::Field(i) => *self.layouts.part_types(types.plain(ty), variant)?.get(*i as usize)?,
            Proj::Index(_) => match &*k {
                TyKind::Array(e, _) | TyKind::Span(e) | TyKind::SpanMut(e) => *e,
                TyKind::Str => types.int(Int::U(8)),
                _ => return None,
            },
        })
    }

    /// The text of a graph.
    pub fn write(&self, m: &Mir) -> String {
        let w = Writer { names: self, m, module: home(m) };
        let mut out = format!("graph {} in {} params {}", quoted(&m.name), self.cx.modules.get(w.module as usize).map_or("?", |x| x.path), m.params);
        if let Some(e) = m.error {
            let _ = write!(out, " error _{e}");
        }
        if !m.counters.is_empty() {
            let _ = write!(out, " counters {}", m.counters.iter().map(|c| format!("_{c}")).collect::<Vec<_>>().join(", "));
        }
        out.push_str(" {\n");
        for (i, l) in m.locals.iter().enumerate() {
            let _ = writeln!(out, "  let _{i}: {}{}{}{}", self.ty(l.ty), l.name.as_ref().map_or(String::new(), |n| format!(" {}", quoted(n))), w.pos(l.pos), if l.lasts { " lasts" } else { "" });
        }
        for (i, b) in m.blocks.iter().enumerate() {
            let _ = writeln!(out, "b{i}{}:", if b.leaving { " leaving" } else { "" });
            for s in &b.stmts {
                let _ = writeln!(out, "  {}{}", w.stmt(&s.kind), w.pos(s.pos));
            }
            let _ = writeln!(out, "  {}{}", w.term(&b.term), w.pos(b.pos));
        }
        out.push_str("}\n");
        out
    }
}

fn step(s: &Proj) -> String {
    match s {
        Proj::Deref => ".d".into(),
        Proj::Field(i) => format!(".{i}"),
        Proj::Variant(i) => format!(".v{i}"),
        Proj::Index(i) => format!("[_{i}]"),
    }
}
/// A place without its types.
pub fn place(p: &Place) -> String {
    format!("_{}{}", p.local, p.steps.iter().map(|s| step(&s.0)).collect::<String>())
}

/// The module that most positions of a graph belong to.
fn home(m: &Mir) -> u32 {
    let all = m.blocks.iter().flat_map(|b| b.stmts.iter().map(|s| s.pos).chain([b.pos])).chain(m.locals.iter().map(|l| l.pos));
    all.filter(|p| *p != Pos::default()).map(|p| p.module).next().unwrap_or(0)
}
fn constant(c: &Const) -> String {
    match c {
        Const::Value(v) => v.to_string(),
        Const::Param(i, n) => format!("param {i} {n}"),
        Const::Error => "error".into(),
    }
}

struct Writer<'w, 'l, 'p, 'a> {
    names: &'w Names<'l, 'p, 'a>,
    m: &'w Mir,
    module: u32,
}

impl Writer<'_, '_, '_, '_> {
    /// The line, the column and the number of bytes, and the module if it is another one.
    fn pos(&self, p: Pos) -> String {
        if p == Pos::default() {
            return String::new();
        }
        let (line, column) = self.names.cx.position(p.module as usize, p.start);
        let module = if p.module == self.module { String::new() } else { format!("{}:", self.names.cx.modules[p.module as usize].path) };
        // Code that the compiler adds has no end.
        let size = if p.end == 0 { String::new() } else { format!("+{}", p.end - p.start) };
        format!(" !{module}{line}:{column}{size}")
    }
    fn place(&self, p: &Place) -> String {
        let mut out = format!("_{}", p.local);
        let (mut ty, mut variant) = (self.m.locals[p.local as usize].ty, 0);
        for (s, to) in &p.steps {
            out.push_str(&step(s));
            if self.names.step(ty, variant, s) != Some(*to) {
                let _ = write!(out, "{{{}}}", self.names.ty(*to));
            }
            variant = if let Proj::Variant(v) = s { *v } else { 0 };
            ty = *to;
        }
        out
    }
    fn operand(&self, o: &Operand) -> String {
        let (c, t) = match o {
            Operand::Copy(p) => return self.place(p),
            Operand::Move(p) => return format!("move {}", self.place(p)),
            Operand::Const(c, t) => (c, t),
        };
        let value = match c {
            Constant::Int(v) => (*v as i128).to_string(),
            Constant::Float(v) if v.is_finite() => format!("{v:?}"),
            Constant::Float(v) => format!("0x{:x}", v.to_bits()),
            Constant::Str(s) => quoted(s),
            Constant::Bytes(s) => Quoted(s).to_string(),
            Constant::Fn(i) => format!("the {}", self.names.instance(i)),
            Constant::Static(d) => format!("address of {}", self.names.def(*d)),
            Constant::Variant(v) => format!("variant {v}"),
            Constant::Unknown => "unknown".into(),
        };
        format!("const {} = {value}", self.names.ty(*t))
    }
    fn list<'o>(&self, list: impl IntoIterator<Item = &'o Operand>) -> String {
        list.into_iter().map(|o| self.operand(o)).collect::<Vec<_>>().join(", ")
    }

    fn stmt(&self, s: &StmtKind) -> String {
        let args = self.list(s.operands());
        match s {
            StmtKind::Assign(p, r) => format!("{} = {}", self.place(p), self.rvalue(r)),
            StmtKind::Overflowing { op, value, overflow, .. } => format!("over {}, {} = {} {args}", self.place(value), self.place(overflow), word(&OPERATORS, op)),
            StmtKind::Assert(o, t) => format!("assert {} else {}", self.operand(o), self.trap(t)),
            StmtKind::CopyMemory { ty, .. } => format!("copy.memory {args} of {}", self.names.ty(*ty)),
            StmtKind::FillMemory { ty, .. } => format!("fill.memory {args} of {}", self.names.ty(*ty)),
            StmtKind::End(l) => format!("end _{l}"),
            StmtKind::Open(p, v) => format!("open {} as {v}", self.place(p)),
            StmtKind::Watch(l, p) => format!("watch _{l} = {}", self.place(p)),
            StmtKind::SpinHint => "pause".into(),
            StmtKind::AtomicStore(..) => format!("atomic.store {args}"),
            StmtKind::VolatileStore(..) => format!("volatile.store {args}"),
            StmtKind::Fence(_, signal) => format!("fence {args}{}", if *signal { " signal" } else { "" }),
            StmtKind::Asm(a) => {
                let one = |o: &AsmOperand| {
                    let register = match &o.register {
                        Register::Class(c) => c.clone(),
                        Register::Named(n) => quoted(n),
                        Register::Symbol => "sym".into(),
                    };
                    let input = o.input.as_ref().map_or(String::new(), |v| format!(" in {}", self.operand(v)));
                    let output = o.output.map_or(String::new(), |l| format!(" out _{l}"));
                    format!("{register}{input}{output}{}", if o.late { " late" } else { "" })
                };
                let o = &a.options;
                let words = [(o.pure, "pure"), (o.no_memory, "nomem"), (o.read_only, "readonly"), (o.no_stack, "nostack"), (o.keeps_flags, "preserves_flags"), (o.no_return, "noreturn")];
                let words: String = words.iter().filter(|w| w.0).map(|w| format!(" {}", w.1)).collect();
                format!("asm {} [{}]{words}", quoted(&a.template), a.operands.iter().map(one).collect::<Vec<_>>().join(", "))
            }
        }
    }

    fn rvalue(&self, r: &Rvalue) -> String {
        let args = self.list(Mir::reads(r));
        match r {
            Rvalue::Use(_) => args,
            Rvalue::Ref(exclusive, p) => format!("&{}{}", if *exclusive { "mut " } else { "" }, self.place(p)),
            Rvalue::Reborrow(p) => format!("reborrow {}", self.place(p)),
            Rvalue::Address(p) => format!("address {}", self.place(p)),
            Rvalue::Variant(p) => format!("variant.of {}", self.place(p)),
            Rvalue::Binary(op, ..) => format!("{} {args}", word(&OPERATORS, op)),
            Rvalue::Checked(op, ..) => format!("checked {} {args}", word(&OPERATORS, op)),
            Rvalue::Neg(_) => format!("neg {args}"),
            Rvalue::CheckedNeg(_) => format!("checked neg {args}"),
            Rvalue::Not(_) => format!("not {args}"),
            Rvalue::Convert(how, _) => format!("convert {} {args}", word(&CONVERSIONS, how)),
            Rvalue::Math(op, _) => format!("math {} {args}", word(&MATH, op)),
            Rvalue::New(v, parts) => format!("new {v} ({})", parts.iter().map(|p| format!("{}: {}", p.0, self.operand(&p.1))).collect::<Vec<_>>().join(", ")),
            Rvalue::Array(_) => format!("array [{args}]"),
            Rvalue::Repeat(_, n) => format!("array [{args}; {n}]"),
            Rvalue::Constants(i, n) => format!("constants {} * {n}", self.names.instance(i)),
            Rvalue::View(..) => format!("view {args}"),
            Rvalue::ViewPtr(_) => format!("view.pointer {args}"),
            Rvalue::ViewLen(_) => format!("view.length {args}"),
            Rvalue::Dyn(_, r) => format!("dyn {args} as {}", self.names.trait_ref(r)),
            Rvalue::Callable(_, t) => format!("callable {args} as {}", self.names.ty(*t)),
            Rvalue::SizeOf(_) => format!("size.of {args}"),
            Rvalue::AlignOf(_) => format!("align.of {args}"),
            Rvalue::Offset(..) => format!("offset {args}"),
            Rvalue::AtomicLoad(..) => format!("atomic.load {args}"),
            Rvalue::Atomic(op, ..) => format!("atomic.{} {args}", word(&UPDATES, op)),
            Rvalue::AtomicExchangeIf(_) => format!("atomic.exchange.if {args}"),
            Rvalue::VolatileLoad(_) => format!("volatile.load {args}"),
            Rvalue::HasFeature(x) => format!("has.feature \"{} {}\"", x.arch, x.name),
        }
    }

    fn trap(&self, t: &Trap) -> String {
        match t {
            Trap::Overflow(op) => format!("overflow {}", word(&OPERATORS, op)),
            Trap::Message(o) => format!("message {}", self.operand(o)),
            Trap::Hole(None) => "hole".into(),
            Trap::Hole(Some(note)) => format!("hole {}", quoted(note)),
            Trap::Requires(text) => format!("requires {}", quoted(text)),
            Trap::Ensures(text) => format!("ensures {}", quoted(text)),
            other => trap_word(other).into(),
        }
    }

    fn term(&self, t: &Term) -> String {
        match t {
            Term::Goto(b) => format!("goto b{b}"),
            Term::Switch(o, cases, other) => format!("switch {} to [{}] else b{other}", self.operand(o), cases.iter().map(|c| format!("{}: b{}", c.0 as i128, c.1)).collect::<Vec<_>>().join(", ")),
            Term::Call(c) => {
                let sig = |s: &FnTy| format!("as fn{}", self.names.signature(s));
                let callee = match &c.callee {
                    Callee::Direct(i) => format!("call {}", self.names.instance(i)),
                    Callee::Foreign(d) => format!("call foreign {}", self.names.def(*d)),
                    Callee::Virtual(i, s) => format!("call virtual {i} {}", sig(s)),
                    Callee::Pointer(o, s) => format!("call pointer {} {}", self.operand(o), sig(s)),
                    Callee::Callable(o, s) => format!("call callable {} {}", self.operand(o), sig(s)),
                    Callee::Abstract(None, s) => format!("call abstract {}", sig(s)),
                    Callee::Abstract(Some((d, args)), s) => format!("call abstract {}{} {}", self.names.def(*d), self.names.args(args), sig(s)),
                };
                let next = c.next.map_or("never".into(), |b| format!("b{b}"));
                let fail = c.fail.as_ref().map_or(String::new(), |(p, b)| format!(" fail {} b{b}", self.place(p)));
                format!("{} = {callee} with ({}) -> {next}{fail}", self.place(&c.dest), self.list(&c.args))
            }
            Term::Drop(p, b) => format!("drop {} -> b{b}", self.place(p)),
            Term::Return => "return".into(),
            Term::Fail => "fail".into(),
            Term::Trap(t) => format!("trap {}", self.trap(t)),
            Term::Unreachable => "unreachable".into(),
        }
    }
}

// ---- reading ----

impl<'l, 'p, 'a> Names<'l, 'p, 'a> {
    /// Reads graphs that belong to this program.
    pub fn read(&self, text: &str) -> Result<Vec<Mir>, ParseError> {
        let mut r = Reader { names: self, cursor: Cursor::new(text)?, module: 0, locals: Vec::new(), lines: HashMap::default() };
        let mut out = Vec::new();
        while *r.peek() != Token::End {
            out.push(r.graph()?);
        }
        Ok(out)
    }
}

struct Reader<'t, 'n, 'l, 'p, 'a> {
    names: &'n Names<'l, 'p, 'a>,
    cursor: Cursor<'t>,
    module: u32,
    locals: Vec<LocalDecl>,
    /// Where the lines of each module start.
    lines: HashMap<u32, Vec<u32>>,
}

impl<'t> std::ops::Deref for Reader<'t, '_, '_, '_, '_> {
    type Target = Cursor<'t>;
    fn deref(&self) -> &Cursor<'t> {
        &self.cursor
    }
}
impl std::ops::DerefMut for Reader<'_, '_, '_, '_, '_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.cursor
    }
}

/// The number in a word such as `_12` or `b3`.
fn numbered(w: &str, letter: char) -> Option<u32> {
    let n = w.strip_prefix(letter)?;
    n.parse().ok().filter(|_| n.bytes().all(|b| b.is_ascii_digit()))
}

impl Reader<'_, '_, '_, '_, '_> {
    fn list<T>(&mut self, close: &str, mut item: impl FnMut(&mut Self) -> Parsed<T>) -> Parsed<Vec<T>> {
        let mut out = Vec::new();
        while !self.takes(close) {
            if !out.is_empty() {
                self.sign(",")?;
            }
            out.push(item(self)?);
        }
        Ok(out)
    }
    fn is_word(&self, word: &str) -> bool {
        matches!(self.peek(), Token::Word(w) if w == word)
    }
    fn small(&mut self, what: &str) -> Parsed<u32> {
        Ok(self.number(what, u32::MAX as u64)? as u32)
    }
    /// A number with a sign, extended to 128 bits.
    fn wide(&mut self) -> Parsed<u128> {
        let Token::Number(n) = self.peek().clone() else { return self.expected("a number") };
        let v = n.parse::<i128>().map_err(|_| self.wrong("this is no number of 128 bits"))?;
        self.at += 1;
        Ok(v as u128)
    }
    /// A word from a table, after a prefix that is gone already.
    fn from<T: Clone>(&self, table: &[(&'static str, T)], w: &str) -> Parsed<T> {
        table.iter().find(|x| x.0 == w).map(|x| x.1.clone()).ok_or_else(|| self.wrong_before(format!("`{w}` has no meaning here")))
    }

    // ---- names and types ----

    fn path(&mut self) -> Parsed<DefId> {
        let name = match self.advance() {
            Token::Word(w) => w,
            Token::Text(t) => String::from_utf8_lossy(&t).into_owned(),
            other => return Err(self.wrong_before(format!("a name is expected here, and this is {other}"))),
        };
        self.names.defs.get(&name).copied().ok_or_else(|| self.wrong_before(format!("this program has no `{name}`")))
    }
    fn mk(&self, k: TyKind) -> Ty {
        self.names.cx.types.mk(k)
    }
    fn within(&mut self) -> Parsed<Ty> {
        self.sign("[")?;
        let t = self.ty()?;
        self.sign("]")?;
        Ok(t)
    }
    fn ty(&mut self) -> Parsed<Ty> {
        use TyKind as T;
        if self.takes("&") {
            let exclusive = self.has("mut");
            let e = self.ty()?;
            return Ok(self.mk(if exclusive { T::RefMut(e) } else { T::Ref(e) }));
        }
        if self.takes("(") {
            let mut list = Vec::new();
            while !self.takes(")") {
                list.push(self.ty()?);
                if !self.takes(",") {
                    self.sign(")")?;
                    break;
                }
            }
            return Ok(self.mk(T::Tuple(list)));
        }
        if self.takes("[") {
            let e = self.ty()?;
            self.sign(";")?;
            let n = self.constant()?;
            self.sign("]")?;
            return Ok(self.mk(T::Array(e, n)));
        }
        let Token::Word(w) = self.peek().clone() else {
            let d = self.path()?;
            let args = self.args()?;
            return Ok(self.mk(T::Adt(d, args)));
        };
        let number = |prefix: char| w.strip_prefix(prefix).filter(|n| n.bytes().all(|b| b.is_ascii_digit())).and_then(|n| n.parse::<u8>().ok());
        let kind = match w.as_str() {
            "error" => Some(T::Error),
            "never" => Some(T::Never),
            "bool" => Some(T::Bool),
            "char" => Some(T::Char),
            "str" => Some(T::Str),
            "isize" => Some(T::Int(Int::Isize)),
            "usize" => Some(T::Int(Int::Usize)),
            "f32" => Some(T::Float(32)),
            "f64" => Some(T::Float(64)),
            _ => number('i').map(|n| T::Int(Int::I(n))).or_else(|| number('u').map(|n| T::Int(Int::U(n)))),
        };
        if let Some(k) = kind {
            self.at += 1;
            return Ok(self.mk(k));
        }
        let k = match w.as_str() {
            "Span" | "SpanMut" | "Ptr" | "PtrMut" => {
                self.at += 1;
                let e = self.within()?;
                match w.as_str() {
                    "Span" => T::Span(e),
                    "SpanMut" => T::SpanMut(e),
                    "Ptr" => T::Ptr(e),
                    _ => T::PtrMut(e),
                }
            }
            "static" => {
                self.at += 1;
                T::Static(self.ty()?)
            }
            "fn" | "callable" => {
                self.at += 1;
                let s = Box::new(self.signature()?);
                if w == "fn" { T::Fn(s) } else { T::Callable(s) }
            }
            "closure" => {
                self.at += 1;
                let c = self.closure()?;
                T::Closure(c, self.args()?)
            }
            "dyn" => {
                self.at += 1;
                T::Dyn(self.trait_ref()?)
            }
            "param" => {
                self.at += 1;
                let (i, n) = self.param()?;
                T::Param(i, n)
            }
            "item" => {
                self.at += 1;
                let n = self.any_word("a name")?;
                self.word("of")?;
                T::Proj(self.trait_ref()?, n.into())
            }
            _ => {
                let d = self.path()?;
                T::Adt(d, self.args()?)
            }
        };
        Ok(self.mk(k))
    }
    fn param(&mut self) -> Parsed<(u32, Rc<str>)> {
        Ok((self.small("a position")?, self.any_word("a name")?.into()))
    }
    fn constant(&mut self) -> Parsed<Const> {
        if self.has("error") {
            return Ok(Const::Error);
        }
        if self.has("param") {
            let (i, n) = self.param()?;
            return Ok(Const::Param(i, n));
        }
        Ok(Const::Value(self.number("a number", u64::MAX)?))
    }
    fn effects(&mut self) -> Parsed<Effects> {
        let mut e = Effects::default();
        self.sign("[")?;
        self.list("]", |r| {
            if r.has("param") {
                let p = r.param()?;
                e.params.push(p);
                return Ok(());
            }
            if r.has("of") {
                let n = r.any_word("a name")?.into();
                let t = r.ty()?;
                e.of.push((t, n));
                return Ok(());
            }
            let w = r.any_word("an effect")?;
            e.known |= r.from(&EFFECTS, &w)?;
            Ok(())
        })?;
        Ok(e)
    }
    fn args(&mut self) -> Parsed<Vec<Arg>> {
        if !self.takes("[") {
            return Ok(Vec::new());
        }
        self.list("]", |r| {
            Ok(if r.has("const") {
                Arg::Const(r.constant()?)
            } else if r.has("effects") {
                Arg::Effects(r.effects()?)
            } else {
                Arg::Ty(r.ty()?)
            })
        })
    }
    fn trait_ref(&mut self) -> Parsed<TraitRef> {
        Ok(TraitRef { def: self.path()?, args: self.args()? })
    }
    fn signature(&mut self) -> Parsed<FnTy> {
        let c = self.has("c");
        self.sign("(")?;
        let params = self.list(")", Self::ty)?;
        let fails = if self.has("fails") { Some(self.ty()?) } else { None };
        self.word("effects")?;
        let effects = self.effects()?;
        self.sign("->")?;
        Ok(FnTy { params, fails, effects, ret: self.ty()?, c })
    }
    fn closure(&mut self) -> Parsed<u32> {
        let owner = self.path()?;
        let k = self.small("the number of a closure")? as usize;
        let all = self.names.cx.closures.borrow();
        let found = all.iter().enumerate().filter(|c| c.1.owner == owner).nth(k).map(|c| c.0 as u32);
        found.ok_or_else(|| self.wrong_before("the function has no such closure"))
    }
    fn instance(&mut self) -> Parsed<Instance> {
        Ok(if self.has("value") {
            Instance::Value(self.path()?, self.args()?)
        } else if self.has("closure") {
            Instance::Closure(self.closure()?, self.args()?)
        } else if self.has("bare") {
            Instance::Bare(self.closure()?, self.args()?)
        } else if self.has("drop") {
            Instance::Drop(self.ty()?)
        } else if self.has("call") {
            Instance::Call(self.ty()?)
        } else if self.has("provided") {
            let (d, args) = (self.path()?, self.args()?);
            self.word("for")?;
            Instance::Provided(d, self.ty()?, args)
        } else if self.has("task") {
            let Some((task, _)) = TASKS.iter().find(|x| self.has(x.1)) else { return Err(self.wrong("what is made of a function that can pause")) };
            Instance::Task(*task, Box::new(self.instance()?))
        } else {
            Instance::Fn(self.path()?, self.args()?)
        })
    }

    // ---- graphs ----

    fn graph(&mut self) -> Parsed<Mir> {
        self.word("graph")?;
        let name = self.utf8()?;
        self.word("in")?;
        let module = self.any_word("a module")?;
        self.module = self.module_named(&module)?;
        self.word("params")?;
        let params = self.small("the number of parameters")? as usize;
        let error = if self.has("error") { Some(self.local()?) } else { None };
        let mut counters = Vec::new();
        if self.has("counters") {
            counters.push(self.local()?);
            while self.takes(",") {
                counters.push(self.local()?);
            }
        }
        self.sign("{")?;
        self.locals.clear();
        while self.has("let") {
            if self.local()? as usize != self.locals.len() {
                return Err(self.wrong_before(format!("the next local is `_{}`", self.locals.len())));
            }
            self.sign(":")?;
            let ty = self.ty()?;
            let name = if let Token::Text(_) = self.peek() { Some(self.utf8()?) } else { None };
            let pos = self.pos()?;
            let lasts = self.has("lasts");
            self.locals.push(LocalDecl { ty, name, pos, lasts });
        }
        let mut blocks = Vec::new();
        while !self.takes("}") {
            if self.block()? as usize != blocks.len() {
                return Err(self.wrong_before(format!("the next block is `b{}`", blocks.len())));
            }
            let leaving = self.has("leaving");
            self.sign(":")?;
            let mut stmts = Vec::new();
            let (term, pos) = loop {
                match self.line()? {
                    Line::Stmt(kind) => stmts.push(Stmt { kind, pos: self.pos()? }),
                    Line::End(t) => break (t, self.pos()?),
                }
            };
            blocks.push(Block { stmts, term, pos, leaving });
        }
        Ok(Mir { name, locals: std::mem::take(&mut self.locals), params, error, counters, blocks })
    }
    fn module_named(&self, path: &str) -> Parsed<u32> {
        let found = self.names.cx.modules.iter().position(|m| m.path == path);
        found.map(|m| m as u32).ok_or_else(|| self.wrong_before(format!("this program has no module `{path}`")))
    }
    fn local(&mut self) -> Parsed<Local> {
        let w = self.any_word("a local")?;
        numbered(&w, '_').ok_or_else(|| self.wrong_before(format!("`{w}` is no local, such as `_1`")))
    }
    fn block(&mut self) -> Parsed<Bb> {
        let w = self.any_word("a block")?;
        numbered(&w, 'b').ok_or_else(|| self.wrong_before(format!("`{w}` is no block, such as `b1`")))
    }
    fn pos(&mut self) -> Parsed<Pos> {
        if !self.takes("!") {
            return Ok(Pos::default());
        }
        let mut module = self.module;
        if let Token::Word(w) = self.peek().clone() {
            self.at += 1;
            module = self.module_named(&w)?;
            self.sign(":")?;
        }
        let place = self.place();
        let line = self.small("a line")? as usize;
        self.sign(":")?;
        let column = self.small("a column")? as usize;
        let text = self.names.cx.modules[module as usize].text;
        let starts = self.lines.entry(module).or_insert_with(|| std::iter::once(0).chain(text.match_indices('\n').map(|(i, _)| i as u32 + 1)).collect());
        let start = starts.get(line.wrapping_sub(1)).copied();
        let rest = start.and_then(|s| text.get(s as usize..));
        let before = rest.map(|r| r.chars().take(column.saturating_sub(1)).map(char::len_utf8).sum::<usize>());
        let (Some(start), Some(before)) = (start, before) else { return Err(error(self.text, place, "the module has no such line")) };
        let start = start + before as u32;
        let end = if self.takes("+") { start + self.small("a number of bytes")? } else { 0 };
        Ok(Pos { module, start, end })
    }

    fn is_place(&self) -> bool {
        matches!(self.peek(), Token::Word(w) if w.starts_with('_'))
    }
    fn place_(&mut self) -> Parsed<Place> {
        let at = self.place();
        let w = self.any_word("a place")?;
        let mut parts = w.split('.');
        let local = parts.next().and_then(|p| numbered(p, '_')).filter(|l| (*l as usize) < self.locals.len());
        let Some(local) = local else { return Err(error(self.text, at, format!("`{w}` begins with no local of this graph"))) };
        let mut p = Place::of(local);
        let mut variant = 0;
        let mut rest: Vec<String> = parts.map(String::from).collect();
        loop {
            for (k, step) in rest.iter().enumerate() {
                let s = match step.as_str() {
                    "d" => Proj::Deref,
                    s if s.starts_with('v') => Proj::Variant(numbered(s, 'v').ok_or_else(|| error(self.text, at, format!("`.{s}` is no step")))?),
                    s => Proj::Field(s.parse().map_err(|_| error(self.text, at, format!("`.{s}` is no step")))?),
                };
                self.step(&mut p, &mut variant, s, k + 1 == rest.len(), at)?;
            }
            rest.clear();
            if self.takes("[") {
                let l = self.local()?;
                self.sign("]")?;
                self.step(&mut p, &mut variant, Proj::Index(l), true, at)?;
            } else if let Token::Word(w) = self.peek().clone()
                && let Some(w) = w.strip_prefix('.') {
                    self.at += 1;
                    rest = w.split('.').map(String::from).collect();
                } else {
                    return Ok(p);
                }
        }
    }
    /// Adds a step, whose type follows in braces if it is not the usual one.
    fn step(&mut self, p: &mut Place, variant: &mut u32, s: Proj, last: bool, at: usize) -> Parsed<()> {
        let before = p.steps.last().map_or(self.locals[p.local as usize].ty, |s| s.1);
        let ty = if last && self.takes("{") {
            let t = self.ty()?;
            self.sign("}")?;
            t
        } else {
            self.names.step(before, *variant, &s).ok_or_else(|| error(self.text, at, "this step is not possible"))?
        };
        *variant = if let Proj::Variant(v) = s { v } else { 0 };
        p.steps.push((s, ty));
        Ok(())
    }
    fn operand(&mut self) -> Parsed<Operand> {
        if self.has("move") {
            return Ok(Operand::Move(self.place_()?));
        }
        if self.is_place() {
            return Ok(Operand::Copy(self.place_()?));
        }
        self.word("const")?;
        let ty = self.ty()?;
        self.sign("=")?;
        let float = matches!(&*self.names.cx.types.kind(self.names.cx.types.plain(ty)), TyKind::Float(_));
        let c = match self.peek().clone() {
            Token::Number(n) if float => {
                let v = match n.strip_prefix("0x") {
                    Some(h) => u64::from_str_radix(h, 16).ok().map(f64::from_bits),
                    None => n.parse().ok(),
                };
                self.at += 1;
                Constant::Float(v.ok_or_else(|| self.wrong_before("this is no float"))?)
            }
            Token::Number(_) => Constant::Int(self.wide()?),
            Token::Text(t) => {
                self.at += 1;
                match &*self.names.cx.types.kind(self.names.cx.types.plain(ty)) {
                    TyKind::Str => Constant::Str(String::from_utf8(t).map_err(|_| self.wrong_before("this text is no UTF-8"))?.into()),
                    _ => Constant::Bytes(t.into()),
                }
            }
            _ if self.has("the") => Constant::Fn(self.instance()?),
            _ if self.has("address") => {
                self.word("of")?;
                Constant::Static(self.path()?)
            }
            _ if self.has("variant") => Constant::Variant(self.small("a variant")?),
            _ if self.has("unknown") => Constant::Unknown,
            _ => return self.expected("a constant"),
        };
        Ok(Operand::Const(c, ty))
    }
    fn comma(&mut self) -> Parsed<Operand> {
        self.sign(",")?;
        self.operand()
    }
    fn trap(&mut self) -> Parsed<Trap> {
        let w = self.any_word("a trap")?;
        Ok(match w.as_str() {
            "overflow" => {
                let op = self.any_word("an operator")?;
                Trap::Overflow(self.from(&OPERATORS, &op)?)
            }
            "message" => Trap::Message(self.operand()?),
            "hole" => Trap::Hole(if let Token::Text(_) = self.peek() { Some(self.utf8()?) } else { None }),
            "requires" => Trap::Requires(self.utf8()?),
            "ensures" => Trap::Ensures(self.utf8()?),
            w => trap_named(w).ok_or_else(|| self.wrong_before(format!("`{w}` has no meaning here")))?,
        })
    }

    /// A statement or the end of a block.
    fn line(&mut self) -> Parsed<Line> {
        if self.is_place() {
            let to = self.place_()?;
            self.sign("=")?;
            if self.is_word("call") {
                return Ok(Line::End(self.call(to)?));
            }
            return Ok(Line::Stmt(StmtKind::Assign(to, self.rvalue()?)));
        }
        let w = self.any_word("a statement")?;
        let end = |t: Term| Ok(Line::End(t));
        match w.as_str() {
            "goto" => return end(Term::Goto(self.block()?)),
            "return" => return end(Term::Return),
            "fail" => return end(Term::Fail),
            "unreachable" => return end(Term::Unreachable),
            "trap" => return end(Term::Trap(self.trap()?)),
            "drop" => {
                let p = self.place_()?;
                self.sign("->")?;
                return end(Term::Drop(p, self.block()?));
            }
            "switch" => {
                let o = self.operand()?;
                self.word("to")?;
                self.sign("[")?;
                let cases = self.list("]", |r| {
                    let c = r.wide()?;
                    r.sign(":")?;
                    Ok((c, r.block()?))
                })?;
                self.word("else")?;
                return end(Term::Switch(o, cases, self.block()?));
            }
            _ => {}
        }
        Ok(Line::Stmt(match w.as_str() {
            "over" => {
                let value = self.place_()?;
                self.sign(",")?;
                let overflow = self.place_()?;
                self.sign("=")?;
                let op = self.any_word("an operator")?;
                let op = self.from(&OPERATORS, &op)?;
                StmtKind::Overflowing { op, a: self.operand()?, b: self.comma()?, value, overflow }
            }
            "assert" => {
                let o = self.operand()?;
                self.word("else")?;
                StmtKind::Assert(o, self.trap()?)
            }
            "copy.memory" => {
                let (to, from, count) = (self.operand()?, self.comma()?, self.comma()?);
                self.word("of")?;
                StmtKind::CopyMemory { to, from, count, ty: self.ty()? }
            }
            "fill.memory" => {
                let (to, byte, count) = (self.operand()?, self.comma()?, self.comma()?);
                self.word("of")?;
                StmtKind::FillMemory { to, byte, count, ty: self.ty()? }
            }
            "end" => StmtKind::End(self.local()?),
            "open" => {
                let p = self.place_()?;
                self.word("as")?;
                StmtKind::Open(p, self.small("a variant")?)
            }
            "watch" => {
                let l = self.local()?;
                self.sign("=")?;
                StmtKind::Watch(l, self.place_()?)
            }
            "pause" => StmtKind::SpinHint,
            "atomic.store" => StmtKind::AtomicStore(self.operand()?, self.comma()?, self.comma()?),
            "volatile.store" => StmtKind::VolatileStore(self.operand()?, self.comma()?),
            "fence" => {
                let o = self.operand()?;
                StmtKind::Fence(o, self.has("signal"))
            }
            "asm" => StmtKind::Asm(Box::new(self.asm()?)),
            _ => return Err(self.wrong_before(format!("there is no statement `{w}`"))),
        }))
    }
    fn asm(&mut self) -> Parsed<Asm> {
        let template = self.utf8()?.into();
        self.sign("[")?;
        let operands = self.list("]", |r| {
            let register = if let Token::Text(_) = r.peek() {
                Register::Named(r.utf8()?)
            } else if r.has("sym") {
                Register::Symbol
            } else {
                Register::Class(r.any_word("a register")?)
            };
            let input = if r.has("in") { Some(r.operand()?) } else { None };
            let output = if r.has("out") { Some(r.local()?) } else { None };
            Ok(AsmOperand { register, input, output, late: r.has("late") })
        })?;
        let mut o = AsmOptions::default();
        for (word, on) in [("pure", &mut o.pure), ("nomem", &mut o.no_memory), ("readonly", &mut o.read_only), ("nostack", &mut o.no_stack), ("preserves_flags", &mut o.keeps_flags), ("noreturn", &mut o.no_return)] {
            *on = self.has(word);
        }
        Ok(Asm { template, operands, options: o })
    }

    fn rvalue(&mut self) -> Parsed<Rvalue> {
        if self.is_place() || self.is_word("move") || self.is_word("const") {
            return Ok(Rvalue::Use(self.operand()?));
        }
        if self.takes("&") {
            let exclusive = self.has("mut");
            return Ok(Rvalue::Ref(exclusive, self.place_()?));
        }
        let w = self.any_word("a value")?;
        if let Some((_, op)) = OPERATORS.iter().find(|x| x.0 == w) {
            return Ok(Rvalue::Binary(*op, self.operand()?, self.comma()?));
        }
        if let Some((_, op)) = w.strip_prefix("atomic.").and_then(|k| UPDATES.iter().find(|x| x.0 == k)) {
            return Ok(Rvalue::Atomic(*op, self.operand()?, self.comma()?, self.comma()?));
        }
        Ok(match w.as_str() {
            "reborrow" => Rvalue::Reborrow(self.place_()?),
            "address" => Rvalue::Address(self.place_()?),
            "variant.of" => Rvalue::Variant(self.place_()?),
            "checked" => {
                let op = self.any_word("an operator")?;
                if op == "neg" {
                    return Ok(Rvalue::CheckedNeg(self.operand()?));
                }
                Rvalue::Checked(self.from(&OPERATORS, &op)?, self.operand()?, self.comma()?)
            }
            "neg" => Rvalue::Neg(self.operand()?),
            "not" => Rvalue::Not(self.operand()?),
            "convert" => {
                let how = self.any_word("a conversion")?;
                Rvalue::Convert(self.from(&CONVERSIONS, &how)?, self.operand()?)
            }
            "math" => {
                let op = self.any_word("an operation")?;
                Rvalue::Math(self.from(&MATH, &op)?, self.operand()?)
            }
            "new" => {
                let v = self.small("a variant")?;
                self.sign("(")?;
                Rvalue::New(v, self.list(")", |r| {
                    let i = r.small("a part")?;
                    r.sign(":")?;
                    Ok((i, r.operand()?))
                })?)
            }
            "array" => {
                self.sign("[")?;
                let mut list = Vec::new();
                while !self.takes("]") {
                    list.push(self.operand()?);
                    if list.len() == 1 && self.takes(";") {
                        let n = self.number("a count", u64::MAX)?;
                        self.sign("]")?;
                        return Ok(Rvalue::Repeat(list.remove(0), n));
                    }
                    if !self.takes(",") {
                        self.sign("]")?;
                        break;
                    }
                }
                Rvalue::Array(list)
            }
            "constants" => {
                let i = self.instance()?;
                self.sign("*")?;
                Rvalue::Constants(i, self.number("a count", u64::MAX)?)
            }
            "view" => Rvalue::View(self.operand()?, self.comma()?),
            "view.pointer" => Rvalue::ViewPtr(self.operand()?),
            "view.length" => Rvalue::ViewLen(self.operand()?),
            "dyn" => {
                let o = self.operand()?;
                self.word("as")?;
                Rvalue::Dyn(o, self.trait_ref()?)
            }
            "callable" => {
                let o = self.operand()?;
                self.word("as")?;
                Rvalue::Callable(o, self.ty()?)
            }
            "size.of" => Rvalue::SizeOf(self.operand()?),
            "align.of" => Rvalue::AlignOf(self.operand()?),
            "offset" => Rvalue::Offset(self.operand()?, self.comma()?),
            "atomic.load" => Rvalue::AtomicLoad(self.operand()?, self.comma()?),
            "atomic.exchange.if" => Rvalue::AtomicExchangeIf(Box::new([self.operand()?, self.comma()?, self.comma()?, self.comma()?, self.comma()?])),
            "volatile.load" => Rvalue::VolatileLoad(self.operand()?),
            "has.feature" => {
                let text = self.utf8()?;
                let found = opoka_target::FEATURES.iter().find(|x| text.split_once(' ') == Some((x.arch.name(), x.name)));
                Rvalue::HasFeature(found.ok_or_else(|| self.wrong_before(format!("no processor has `{text}`")))?)
            }
            _ => return Err(self.wrong_before(format!("there is no operation `{w}`"))),
        })
    }

    fn call(&mut self, dest: Place) -> Parsed<Term> {
        self.word("call")?;
        let callee = if self.has("foreign") {
            Callee::Foreign(self.path()?)
        } else if self.has("virtual") {
            let i = self.small("a position")?;
            Callee::Virtual(i, self.as_signature()?)
        } else if self.has("pointer") {
            Callee::Pointer(self.operand()?, self.as_signature()?)
        } else if self.has("callable") {
            Callee::Callable(self.operand()?, self.as_signature()?)
        } else if self.has("abstract") {
            let d = if self.is_word("as") { None } else { Some((self.path()?, self.args()?)) };
            Callee::Abstract(d, self.as_signature()?)
        } else {
            Callee::Direct(self.instance()?)
        };
        self.word("with")?;
        self.sign("(")?;
        let args = self.list(")", Self::operand)?;
        self.sign("->")?;
        let next = if self.has("never") { None } else { Some(self.block()?) };
        let fail = if self.has("fail") { Some((self.place_()?, self.block()?)) } else { None };
        Ok(Term::Call(Box::new(Call { callee, args, dest, next, fail })))
    }
    fn as_signature(&mut self) -> Parsed<Box<FnTy>> {
        self.word("as")?;
        self.word("fn")?;
        Ok(Box::new(self.signature()?))
    }
}

enum Line {
    Stmt(StmtKind),
    End(Term),
}

impl Mir {
    /// The text of this graph alone. For many, [`Names`] is made once.
    pub fn show(&self, layouts: &Layouts) -> String {
        Names::new(layouts).write(self)
    }
}
