//! Functions that can pause (CON-10, EFF-16). Such a function runs in a frame, which whoever starts it provides and
//! never moves. The frame holds the parameters, the locals that are needed after a pause, and room for the frame of the
//! function that it waits for. To go on, its code is called again: it goes to the state that the frame names.
//!
//! What a function calls with `await` runs at once, inside the same call. If that pauses, every caller up to the one that
//! has started the task returns, and leaves its state in its frame.

use crate::build::{Builder, Unsupported};
use crate::layout::Layouts;
use crate::mir::*;
use crate::verify::{each_local_of, each_local_of_end, locals_of};
use opoka_types::cx::Cx;
use opoka_types::ty::*;
use opoka_types::Program;
use rustc_hash::FxHashSet as HashSet;
use std::rc::Rc;

/// What the compiler makes of a function that can pause. The first parameter of `Begin` and `Resume` is the frame, as a
/// `PtrMut[u8]`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Task {
    /// The size of the frame.
    Size,
    Align,
    /// Puts the arguments, which are the other parameters, into a new frame.
    Begin,
    /// Runs until the function pauses or ends. Takes the context of the task and the places for the result and, if the
    /// function can fail, for the error. Returns one of the numbers below.
    Resume,
}

/// Each with its name.
pub const TASKS: [(Task, &str); 4] = [(Task::Size, "size"), (Task::Align, "align"), (Task::Begin, "begin"), (Task::Resume, "resume")];

pub const PAUSED: u128 = 0;
pub const RETURNED: u128 = 1;
pub const FAILED: u128 = 2;

/// The frame of a function that can pause.
pub struct Frame {
    /// A tuple: the number of the state, the parameters, the locals that outlive a pause, and room for other frames.
    ty: Ty,
    /// The field of each local that is kept.
    fields: Vec<Option<u32>>,
    room: Option<u32>,
    graph: Mir,
}

/// The alignment of the room for other frames. More is made of it when the program runs.
const ROOM_ALIGN: u64 = 16;

type Answer<T> = Result<T, Unsupported>;

/// Whether a function can pause.
pub fn suspends(cx: &Cx, i: &Instance) -> bool {
    let effects = match i {
        Instance::Fn(d, args) => cx.types.subst_fn(&cx.sig(*d).ty, args).effects,
        Instance::Closure(c, args) => cx.closure_sig(*c, args).effects,
        _ => return false,
    };
    effects.known & SUSPEND != 0
}

/// What an `await` waits for.
enum Wait<'m> {
    /// Another function.
    For(&'m Instance),
    /// Whoever lets the task go on.
    Pause,
}

fn waits<'m>(cx: &Cx, b: &'m Block) -> Option<(Wait<'m>, &'m Call)> {
    let Term::Call(c) = &b.term else { return None };
    let Callee::Direct(i) = &c.callee else { return None };
    match operation(cx, i) {
        Some("task_pause") => Some((Wait::Pause, c)),
        Some(_) => None,
        None => suspends(cx, i).then_some((Wait::For(i), c)),
    }
}
/// The name of an operation of the compiler that a call in a graph still stands for.
fn operation<'a>(cx: &Cx<'a>, i: &Instance) -> Option<&'a str> {
    if let Instance::Fn(d, _) = i { cx.is_intrinsic(*d).then(|| cx.def(*d).name) } else { None }
}

/// Which locals have to be in the frame: those that hold something before a pause that is used after it. What a borrow
/// or a pointer leads to counts as used until the local ends. Those that the frame does not get hold nothing after a
/// pause, and the verifier looks at that.
fn kept(cx: &Cx, m: &Mir) -> HashSet<Local> {
    let direct = |p: &Place| !p.steps.iter().any(|s| s.0 == Proj::Deref);
    let mut lent: HashSet<Local> = HashSet::default();
    for s in m.blocks.iter().flat_map(|b| &b.stmts) {
        if let StmtKind::Assign(_, Rvalue::Ref(_, p) | Rvalue::Address(p)) = &s.kind
            && direct(p) {
                lent.insert(p.local);
            }
    }
    // Forward: what may hold something.
    let step = |s: &StmtKind, set: &mut HashSet<Local>| {
        if let StmtKind::End(l) = s { set.remove(l); } else { each_local_of(s, &mut |l| { set.insert(l); }) }
    };
    let mut before: Vec<Option<HashSet<Local>>> = vec![None; m.blocks.len()];
    before[0] = Some(HashSet::default());
    let mut work = vec![0usize];
    while let Some(b) = work.pop() {
        let mut set = before[b].clone().expect("something leads here");
        m.blocks[b].stmts.iter().for_each(|s| step(&s.kind, &mut set));
        each_local_of_end(&m.blocks[b].term, &mut |l| { set.insert(l); });
        for next in m.blocks[b].term.successors() {
            let old = before[next as usize].get_or_insert_with(|| { work.push(next as usize); HashSet::default() });
            let n = old.len();
            old.extend(set.iter().copied());
            if old.len() > n && !work.contains(&(next as usize)) {
                work.push(next as usize);
            }
        }
    }
    // Backward: what is read before it is written.
    let used_at_end = |t: &Term, set: &mut HashSet<Local>| {
        let whole = |p: &Place| p.steps.is_empty();
        if let Term::Call(c) = t {
            c.fail.iter().map(|f| &f.0).chain([&c.dest]).filter(|p| whole(p)).for_each(|p| { set.remove(&p.local); });
            let reads = c.args.iter().chain(if let Callee::Pointer(o, _) | Callee::Callable(o, _) = &c.callee { Some(o) } else { None });
            for o in reads {
                if let Operand::Copy(p) | Operand::Move(p) = o {
                    locals_of(p, &mut |l| { set.insert(l); });
                }
            }
            c.fail.iter().map(|f| &f.0).chain([&c.dest]).filter(|p| !whole(p)).for_each(|p| locals_of(p, &mut |l| { set.insert(l); }));
            return;
        }
        match t {
            Term::Return => { set.insert(0); }
            Term::Fail => set.extend(m.error),
            _ => each_local_of_end(t, &mut |l| { set.insert(l); }),
        }
    };
    let used = |s: &StmtKind, set: &mut HashSet<Local>| {
        let written: Vec<Local> = match s {
            StmtKind::Assign(to, _) if to.steps.is_empty() => vec![to.local],
            StmtKind::Overflowing { value, overflow, .. } => [value, overflow].into_iter().filter(|p| p.steps.is_empty()).map(|p| p.local).collect(),
            StmtKind::End(l) => vec![*l],
            _ => Vec::new(),
        };
        written.iter().for_each(|l| { set.remove(l); });
        // What is written whole is not read by that, unless it is also an operand.
        let mut seen: Vec<Local> = Vec::new();
        each_local_of(s, &mut |l| seen.push(l));
        for l in written {
            if let Some(i) = seen.iter().position(|x| *x == l) {
                seen.swap_remove(i);
            }
        }
        set.extend(seen);
    };
    let mut start: Vec<HashSet<Local>> = vec![HashSet::default(); m.blocks.len()];
    loop {
        let mut changed = false;
        for b in (0..m.blocks.len()).rev() {
            let mut set = HashSet::default();
            m.blocks[b].term.successors().iter().for_each(|s| set.extend(start[*s as usize].iter().copied()));
            used_at_end(&m.blocks[b].term, &mut set);
            m.blocks[b].stmts.iter().rev().for_each(|s| used(&s.kind, &mut set));
            if set != start[b] {
                start[b] = set;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut out: HashSet<Local> = (1..=m.params as Local).collect();
    for (b, block) in m.blocks.iter().enumerate() {
        let (Some(set), Some((_, call))) = (&before[b], waits(cx, block)) else { continue };
        let mut now = set.clone();
        block.stmts.iter().for_each(|s| step(&s.kind, &mut now));
        // The places for the result and the error are found again after the pause.
        let mut needed: HashSet<Local> = HashSet::default();
        for (p, next) in call.next.iter().map(|b| (&call.dest, *b)).chain(call.fail.iter().map(|f| (&f.0, f.1))) {
            let written = p.steps.is_empty().then_some(p.local);
            needed.extend(start[next as usize].iter().filter(|l| Some(**l) != written));
            if written.is_none() {
                locals_of(p, &mut |l| { needed.insert(l); });
            }
        }
        out.extend(now.iter().filter(|l| lent.contains(l) || needed.contains(l)));
    }
    out
}

/// The frame of a function, which is found once.
fn frame<'a>(p: &Program<'a>, layouts: &Layouts<'_, 'a>, i: &Instance) -> Answer<Rc<Frame>> {
    let cx = layouts.cx;
    match layouts.frames.borrow().get(i) {
        Some(Some(f)) => return Ok(f.clone()),
        Some(None) => {
            let name = crate::name_of(p, i);
            let pos = if let Instance::Fn(d, _) = i { Pos { module: cx.def(*d).module as u32, start: cx.def(*d).node.span.start, end: cx.def(*d).node.span.end } } else { Pos::default() };
            return Err(Unsupported { pos, message: format!("`{name}` waits for a run of itself, so nothing says how much memory it needs; let a task of its own do that, with `spawn` of a `std.task.Scope`") });
        }
        None => {}
    }
    layouts.frames.borrow_mut().insert(i.clone(), None);
    let done = make_frame(p, layouts, i);
    match &done {
        Ok(f) => layouts.frames.borrow_mut().insert(i.clone(), Some(f.clone())),
        Err(_) => layouts.frames.borrow_mut().remove(i),
    };
    done
}

/// Whether a function waits for a run of itself, directly or through others, and where. Then its frame has no end.
pub fn endless<'a>(p: &Program<'a>, layouts: &Layouts<'_, 'a>, i: &Instance) -> Option<(Pos, String)> {
    fn look<'a>(p: &Program<'a>, layouts: &Layouts<'_, 'a>, i: &Instance, open: &mut Vec<Instance>, done: &mut HashSet<Instance>) -> Option<(Pos, String)> {
        if !done.insert(i.clone()) {
            return None;
        }
        let graph = crate::ready(p, layouts, i).ok()?;
        open.push(i.clone());
        for b in &graph.blocks {
            let Some((Wait::For(callee), _)) = waits(layouts.cx, b) else { continue };
            if open.contains(callee) {
                return Some((b.pos, crate::name_of(p, callee)));
            }
            let found = look(p, layouts, callee, open, done);
            if found.is_some() {
                return found;
            }
        }
        open.pop();
        None
    }
    look(p, layouts, i, &mut Vec::new(), &mut HashSet::default())
}

fn make_frame<'a>(p: &Program<'a>, layouts: &Layouts<'_, 'a>, i: &Instance) -> Answer<Rc<Frame>> {
    let cx = layouts.cx;
    let graph = crate::ready(p, layouts, i)?;
    let kept = kept(cx, &graph);
    let mut types = vec![cx.types.int(Int::U(32))];
    let mut fields = vec![None; graph.locals.len()];
    for (l, local) in graph.locals.iter().enumerate() {
        if kept.contains(&(l as Local)) {
            fields[l] = Some(types.len() as u32);
            types.push(local.ty);
        }
    }
    let mut room = 0;
    for b in &graph.blocks {
        if let Some((Wait::For(callee), _)) = waits(cx, b) {
            let f = frame(p, layouts, callee)?;
            let (size, align) = size_of(layouts, &f, b.pos)?;
            room = room.max(size + align.saturating_sub(ROOM_ALIGN));
        }
    }
    let place = (room > 0).then_some(types.len() as u32);
    if room > 0 {
        types.push(cx.types.mk(TyKind::Array(cx.types.int(Int::U(128)), Const::Value(room.div_ceil(ROOM_ALIGN)))));
    }
    Ok(Rc::new(Frame { ty: cx.types.mk(TyKind::Tuple(types)), fields, room: place, graph }))
}
fn size_of(layouts: &Layouts, f: &Frame, pos: Pos) -> Answer<(u64, u64)> {
    let l = layouts.of(f.ty).map_err(|_| Unsupported { pos, message: "the frame of a function that can pause is larger than memory".into() })?;
    Ok((l.size, l.align))
}

/// The types of the parameters of `Begin` and `Resume` for a function with this signature, and of what they return.
fn signature(cx: &Cx, task: Task, params: &[Ty], ret: Ty, fails: Option<Ty>) -> (Vec<Ty>, Ty) {
    let t = &cx.types;
    let pointer = |to: Ty| t.mk(TyKind::PtrMut(to));
    let frame = pointer(t.int(Int::U(8)));
    match task {
        Task::Size | Task::Align => (Vec::new(), t.usize()),
        Task::Begin => (std::iter::once(frame).chain(params.iter().copied()).collect(), t.unit()),
        Task::Resume => ([frame, pointer(t.unit()), pointer(ret)].into_iter().chain(fails.map(pointer)).collect(), t.int(Int::U(32))),
    }
}

/// The graph of one of the functions that the compiler makes of a function that can pause.
pub fn make<'a>(p: &Program<'a>, layouts: &Layouts<'_, 'a>, task: Task, i: &Instance, name: String) -> Answer<Mir> {
    let f = frame(p, layouts, i)?;
    let g = &f.graph;
    let mut b = Builder::new(layouts, name, Vec::new(), Rc::default(), true, 0);
    b.mir.blocks[1].term = Term::Return;
    let types: Vec<Ty> = g.locals[1..=g.params].iter().map(|l| l.ty).collect();
    let (params, ret) = signature(layouts.cx, task, &types, g.locals[0].ty, g.error.map(|e| g.locals[e as usize].ty));
    b.local(ret, None);
    params.iter().for_each(|t| { b.local(*t, None); });
    b.mir.params = params.len();
    match task {
        Task::Size | Task::Align => {
            let (size, align) = size_of(layouts, &f, Pos::default())?;
            let v = b.size(if task == Task::Size { size } else { align });
            b.assign(Place::of(0), Rvalue::Use(v));
        }
        Task::Begin => {
            let frame = start(&mut b, &f);
            let zero = b.int(0, layouts.cx.types.int(Int::U(32)));
            b.assign(frame.then(Proj::Field(0), layouts.cx.types.int(Int::U(32))), Rvalue::Use(zero));
            for (k, t) in types.iter().enumerate() {
                let field = f.fields[k + 1].expect("parameters are kept");
                let v = b.take(Place::of(k as Local + 2));
                b.assign(frame.then(Proj::Field(field), *t), Rvalue::Use(v));
            }
            b.assign(Place::of(0), Rvalue::New(0, Vec::new()));
        }
        Task::Resume => return resume(b, &f),
    }
    b.goto(1);
    b.finish()
}

/// The place of the frame behind the first parameter.
fn start(b: &mut Builder, f: &Frame) -> Place {
    let pointer = b.mk(TyKind::PtrMut(f.ty));
    let l = b.local(pointer, None);
    b.assign(Place::of(l), Rvalue::Convert(Convert::Bits, Operand::Copy(Place::of(1))));
    Place::of(l).then(Proj::Deref, f.ty)
}

/// Writes the code of a function that goes on where it has paused.
struct Resumed<'x, 'p, 'a, 'b> {
    b: Builder<'p, 'a, 'b>,
    f: &'x Frame,
    frame: Place,
    /// Where each local that is not kept is now, and each block.
    locals: Vec<Local>,
    blocks: Vec<Bb>,
    /// The blocks that the states stand for, from 1.
    states: Vec<Bb>,
}

fn resume(mut b: Builder, f: &Frame) -> Answer<Mir> {
    let g = &f.graph;
    let u32_ = b.cx.types.int(Int::U(32));
    let frame = start(&mut b, f);
    let locals = g.locals.iter().enumerate().map(|(l, x)| if f.fields[l].is_some() { 0 } else { b.mir.locals.push(x.clone()); b.mir.locals.len() as Local - 1 }).collect();
    let blocks: Vec<Bb> = g.blocks.iter().map(|_| b.block()).collect();
    let (entry, paused) = (b.at, b.block());
    let mut r = Resumed { b, f, frame: frame.clone(), locals, blocks, states: Vec::new() };
    for (i, block) in g.blocks.iter().enumerate() {
        r.b.start(r.blocks[i]);
        r.b.leaving = block.leaving;
        for s in &block.stmts {
            r.b.pos = s.pos;
            r.stmt(&s.kind);
        }
        r.b.pos = block.pos;
        match waits(r.b.cx, block) {
            Some((wait, call)) => r.wait(wait, call, paused)?,
            None => r.term(&block.term),
        }
    }
    let Resumed { mut b, blocks, states, .. } = r;
    b.leaving = false;
    b.pos = g.blocks[0].pos;
    // A pause returns the number for it.
    b.start(paused);
    let v = b.int(PAUSED, u32_);
    b.assign(Place::of(0), Rvalue::Use(v));
    b.goto(1);
    let lost = b.block();
    b.start(entry);
    let cases = std::iter::once(blocks[0]).chain(states).enumerate().map(|(i, x)| (i as u128, x)).collect();
    b.end(Term::Switch(Operand::Copy(frame.then(Proj::Field(0), u32_)), cases, lost));
    b.finish()
}

impl Resumed<'_, '_, '_, '_> {
    /// A place of the function, where it is now.
    fn place(&mut self, p: &Place) -> Place {
        let mut out = match self.f.fields[p.local as usize] {
            Some(k) => self.frame.then(Proj::Field(k), self.f.graph.locals[p.local as usize].ty),
            None => Place::of(self.locals[p.local as usize]),
        };
        for (step, ty) in &p.steps {
            let step = match step {
                Proj::Index(l) => match self.f.fields[*l as usize] {
                    // An index is a local of its own.
                    Some(k) => {
                        let usize_ = self.b.usize();
                        let i = self.b.local(usize_, None);
                        let from = self.frame.then(Proj::Field(k), usize_);
                        self.b.assign(Place::of(i), Rvalue::Use(Operand::Copy(from)));
                        Proj::Index(i)
                    }
                    None => Proj::Index(self.locals[*l as usize]),
                },
                s => s.clone(),
            };
            out.steps.push((step, *ty));
        }
        out
    }
    fn operand(&mut self, o: &Operand) -> Operand {
        match o {
            Operand::Copy(p) => Operand::Copy(self.place(p)),
            Operand::Move(p) => Operand::Move(self.place(p)),
            Operand::Const(..) => o.clone(),
        }
    }

    fn stmt(&mut self, s: &StmtKind) {
        let new = match s {
            StmtKind::Assign(to, r) => {
                let r = self.rvalue(r);
                StmtKind::Assign(self.place(to), r)
            }
            StmtKind::Overflowing { op, a, b, value, overflow } => {
                let (a, b) = (self.operand(a), self.operand(b));
                StmtKind::Overflowing { op: *op, a, b, value: self.place(value), overflow: self.place(overflow) }
            }
            StmtKind::Assert(o, t) => {
                let o = self.operand(o);
                StmtKind::Assert(o, self.trap(t))
            }
            StmtKind::CopyMemory { to, from, count, ty } => StmtKind::CopyMemory { to: self.operand(to), from: self.operand(from), count: self.operand(count), ty: *ty },
            StmtKind::FillMemory { to, byte, count, ty } => StmtKind::FillMemory { to: self.operand(to), byte: self.operand(byte), count: self.operand(count), ty: *ty },
            StmtKind::End(l) if self.f.fields[*l as usize].is_some() => return,
            StmtKind::End(l) => StmtKind::End(self.locals[*l as usize]),
            StmtKind::AtomicStore(a, b, c) => StmtKind::AtomicStore(self.operand(a), self.operand(b), self.operand(c)),
            StmtKind::Fence(o, signal) => StmtKind::Fence(self.operand(o), *signal),
            StmtKind::VolatileStore(a, b) => StmtKind::VolatileStore(self.operand(a), self.operand(b)),
            StmtKind::Asm(a) => {
                let mut a = a.clone();
                let mut results = Vec::new();
                for o in &mut a.operands {
                    o.input = o.input.as_ref().map(|x| self.operand(x));
                    if let Some(l) = o.output {
                        o.output = Some(match self.f.fields[l as usize] {
                            // It is written as a whole, and then goes to the frame.
                            Some(_) => {
                                let ty = self.f.graph.locals[l as usize].ty;
                                let to = self.b.local(ty, None);
                                results.push((l, to));
                                to
                            }
                            None => self.locals[l as usize],
                        });
                    }
                }
                self.b.push(StmtKind::Asm(a));
                for (l, from) in results {
                    let to = self.place(&Place::of(l));
                    self.b.assign(to, Rvalue::Use(Operand::Copy(Place::of(from))));
                }
                return;
            }
            StmtKind::SpinHint | StmtKind::Open(..) | StmtKind::Watch(..) => s.clone(),
        };
        self.b.push(new);
    }

    fn rvalue(&mut self, r: &Rvalue) -> Rvalue {
        let two = |s: &mut Self, a: &Operand, b: &Operand| (s.operand(a), s.operand(b));
        match r {
            Rvalue::Use(o) => Rvalue::Use(self.operand(o)),
            Rvalue::Ref(x, p) => Rvalue::Ref(*x, self.place(p)),
            Rvalue::Reborrow(p) => Rvalue::Reborrow(self.place(p)),
            Rvalue::Address(p) => Rvalue::Address(self.place(p)),
            Rvalue::Binary(op, a, b) => { let (a, b) = two(self, a, b); Rvalue::Binary(*op, a, b) }
            Rvalue::Checked(op, a, b) => { let (a, b) = two(self, a, b); Rvalue::Checked(*op, a, b) }
            Rvalue::Neg(o) => Rvalue::Neg(self.operand(o)),
            Rvalue::CheckedNeg(o) => Rvalue::CheckedNeg(self.operand(o)),
            Rvalue::Not(o) => Rvalue::Not(self.operand(o)),
            Rvalue::Convert(c, o) => Rvalue::Convert(*c, self.operand(o)),
            Rvalue::Math(op, o) => Rvalue::Math(*op, self.operand(o)),
            Rvalue::New(v, parts) => Rvalue::New(*v, parts.iter().map(|(i, o)| (*i, self.operand(o))).collect()),
            Rvalue::Array(parts) => Rvalue::Array(parts.iter().map(|o| self.operand(o)).collect()),
            Rvalue::Repeat(o, n) => Rvalue::Repeat(self.operand(o), *n),
            Rvalue::Constants(..) | Rvalue::HasFeature(_) => r.clone(),
            Rvalue::Variant(p) => Rvalue::Variant(self.place(p)),
            Rvalue::View(a, b) => { let (a, b) = two(self, a, b); Rvalue::View(a, b) }
            Rvalue::ViewPtr(o) => Rvalue::ViewPtr(self.operand(o)),
            Rvalue::ViewLen(o) => Rvalue::ViewLen(self.operand(o)),
            Rvalue::Dyn(o, t) => Rvalue::Dyn(self.operand(o), t.clone()),
            Rvalue::SizeOf(o) => Rvalue::SizeOf(self.operand(o)),
            Rvalue::AlignOf(o) => Rvalue::AlignOf(self.operand(o)),
            Rvalue::Callable(o, t) => Rvalue::Callable(self.operand(o), *t),
            Rvalue::Offset(a, b) => { let (a, b) = two(self, a, b); Rvalue::Offset(a, b) }
            Rvalue::AtomicLoad(a, b) => { let (a, b) = two(self, a, b); Rvalue::AtomicLoad(a, b) }
            Rvalue::Atomic(op, a, b, c) => { let (a, b) = two(self, a, b); Rvalue::Atomic(*op, a, b, self.operand(c)) }
            Rvalue::AtomicExchangeIf(list) => {
                let mut all = list.clone();
                for x in all.iter_mut() {
                    *x = self.operand(x);
                }
                Rvalue::AtomicExchangeIf(all)
            }
            Rvalue::VolatileLoad(o) => Rvalue::VolatileLoad(self.operand(o)),
        }
    }
    fn trap(&mut self, t: &Trap) -> Trap {
        if let Trap::Message(o) = t { Trap::Message(self.operand(o)) } else { t.clone() }
    }

    fn term(&mut self, t: &Term) {
        let to = |s: &Self, b: &Bb| s.blocks[*b as usize];
        let new = match t {
            Term::Goto(b) => Term::Goto(to(self, b)),
            Term::Switch(o, cases, other) => {
                let o = self.operand(o);
                Term::Switch(o, cases.iter().map(|c| (c.0, to(self, &c.1))).collect(), to(self, other))
            }
            Term::Call(c) if matches!(&c.callee, Callee::Direct(i) if operation(self.b.cx, i) == Some("task_context")) => {
                let dest = self.place(&c.dest);
                self.b.assign(dest, Rvalue::Use(Operand::Copy(Place::of(2))));
                Term::Goto(to(self, &c.next.expect("this returns")))
            }
            Term::Call(c) => {
                let callee = match &c.callee {
                    Callee::Pointer(o, s) => Callee::Pointer(self.operand(o), s.clone()),
                    Callee::Callable(o, s) => Callee::Callable(self.operand(o), s.clone()),
                    x => x.clone(),
                };
                let args = c.args.iter().map(|a| self.operand(a)).collect();
                let dest = self.place(&c.dest);
                let fail = c.fail.as_ref().map(|(p, b)| (self.place(p), to(self, b)));
                Term::Call(Box::new(Call { callee, args, dest, next: c.next.as_ref().map(|b| to(self, b)), fail }))
            }
            Term::Drop(p, next) => Term::Drop(self.place(p), to(self, next)),
            Term::Return => return self.ends(Some(0), 3, RETURNED),
            Term::Fail => return self.ends(self.f.graph.error, 4, FAILED),
            Term::Trap(t) => Term::Trap(self.trap(t)),
            Term::Unreachable => Term::Unreachable,
        };
        self.b.end(new);
    }
    /// The function returns or fails: what a local holds goes to where a parameter points.
    fn ends(&mut self, from: Option<Local>, to: Local, how: u128) {
        if let Some(l) = from {
            let ty = self.f.graph.locals[l as usize].ty;
            let v = self.place(&Place::of(l));
            let v = self.b.take(v);
            self.b.assign(Place::of(to).then(Proj::Deref, ty), Rvalue::Use(v));
        }
        let code = self.b.int(how, self.b.cx.types.int(Int::U(32)));
        self.b.assign(Place::of(0), Rvalue::Use(code));
        self.b.goto(1);
    }

    /// Notes in the frame where the function goes on after a pause.
    fn state(&mut self) -> Bb {
        let next = self.b.block();
        self.states.push(next);
        let u32_ = self.b.cx.types.int(Int::U(32));
        let v = self.b.int(self.states.len() as u128, u32_);
        self.b.assign(self.frame.then(Proj::Field(0), u32_), Rvalue::Use(v));
        next
    }

    /// The end of a block that waits. The parts of the frame have been changed by the statements before it.
    fn wait(&mut self, wait: Wait, c: &Call, paused: Bb) -> Answer<()> {
        let Wait::For(callee) = wait else {
            let next = self.state();
            self.b.goto(paused);
            self.b.start(next);
            let dest = self.place(&c.dest);
            self.b.assign(dest, Rvalue::New(0, Vec::new()));
            let after = self.blocks[c.next.expect("a pause ends") as usize];
            self.b.goto(after);
            return Ok(());
        };
        let args: Vec<Operand> = c.args.iter().map(|a| self.operand(a)).collect();
        let room = self.room(callee)?;
        let unit = self.b.unit();
        let nothing = self.b.local(unit, None);
        let begin = Callee::Direct(Instance::Task(Task::Begin, Box::new(callee.clone())));
        self.b.call(begin, std::iter::once(room).chain(args).collect(), Place::of(nothing));
        // From here, the code runs again after each pause of the callee.
        let again = self.state();
        self.b.goto(again);
        self.b.start(again);
        let mut list = vec![self.room(callee)?, Operand::Copy(Place::of(2))];
        let mut results = Vec::new();
        for to in std::iter::once(&c.dest).chain(c.fail.as_ref().map(|f| &f.0)) {
            let to = self.place(to);
            let t = to.ty(&self.b.mir);
            let pointer = self.b.mk(TyKind::PtrMut(t));
            let l = self.b.local(pointer, None);
            self.b.assign(Place::of(l), Rvalue::Address(to.clone()));
            list.push(Operand::Copy(Place::of(l)));
            results.push((to, Place::of(l).then(Proj::Deref, t)));
        }
        let u32_ = self.b.cx.types.int(Int::U(32));
        let how = self.b.local(u32_, None);
        self.b.call(Callee::Direct(Instance::Task(Task::Resume, Box::new(callee.clone()))), list, Place::of(how));
        let ends = [(RETURNED, c.next), (FAILED, c.fail.as_ref().map(|f| f.1))];
        let mut cases = vec![(PAUSED, paused)];
        let filled: Vec<(Bb, Bb)> = ends.iter().filter_map(|(how, b)| b.map(|b| { let x = self.b.block(); cases.push((*how, x)); (x, self.blocks[b as usize]) })).collect();
        let lost = self.b.block();
        self.b.end(Term::Switch(Operand::Copy(Place::of(how)), cases, lost));
        if c.next.is_none() {
            results.remove(0);
        }
        for ((x, next), (to, from)) in filled.into_iter().zip(results) {
            // The value is there already. This says so in the graph.
            self.b.start(x);
            self.b.assign(to, Rvalue::Use(Operand::Move(from)));
            self.b.goto(next);
        }
        Ok(())
    }

    /// A pointer to the room for the frame of a function.
    fn room(&mut self, callee: &Instance) -> Answer<Operand> {
        let field = self.f.room.expect("there is room if the function waits for another");
        let align = {
            let frames = self.b.layouts.frames.borrow();
            let f = frames.get(callee).and_then(|f| f.clone()).expect("it has been found for the size of the room");
            size_of(self.b.layouts, &f, self.b.pos)?.1
        };
        let types = &self.b.cx.types;
        let TyKind::Tuple(parts) = &*types.kind(self.f.ty) else { unreachable!("a frame is a tuple") };
        let (whole, bytes) = (parts[field as usize], types.mk(TyKind::PtrMut(types.int(Int::U(8)))));
        let pointer = types.mk(TyKind::PtrMut(whole));
        let l = self.b.local(pointer, None);
        self.b.assign(Place::of(l), Rvalue::Address(self.frame.then(Proj::Field(field), whole)));
        let mut from = Operand::Copy(Place::of(l));
        if align > ROOM_ALIGN {
            // The frame never moves, so this is the same place every time.
            let usize_ = self.b.usize();
            let (address, more, rounded) = (self.b.local(usize_, None), self.b.local(usize_, None), self.b.local(usize_, None));
            self.b.assign(Place::of(address), Rvalue::Convert(Convert::Bits, from));
            let (add, mask) = (self.b.size(align - 1), self.b.size(!(align - 1)));
            self.b.assign(Place::of(more), Rvalue::Binary(BinOp::Add, Operand::Copy(Place::of(address)), add));
            self.b.assign(Place::of(rounded), Rvalue::Binary(BinOp::And, Operand::Copy(Place::of(more)), mask));
            from = Operand::Copy(Place::of(rounded));
        }
        let out = self.b.local(bytes, None);
        self.b.assign(Place::of(out), Rvalue::Convert(Convert::Bits, from));
        Ok(Operand::Copy(Place::of(out)))
    }
}
