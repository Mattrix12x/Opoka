//! Follows the values that numbers can have through the graph of each function: an interval for each variable, and
//! what conditions say about them. It only speaks when something is so for every run that comes there: a check that
//! always fails, a condition that never changes, a function that never comes back from itself.

use crate::Found;
use opoka_mir::mir::*;
use opoka_mir::{lower, Layouts};
use opoka_tree::{field as f, Kind as K, Node, Span};
use opoka_types::cx::DefKind;
use opoka_types::ty::{Int, Ty, TyKind};
use opoka_types::Program;
use std::collections::{BTreeMap, HashSet};

/// The least and the greatest value.
type Range = (i128, i128);

pub fn check<'a>(p: &Program<'a>, found: &Found<'_, 'a>, chosen: &[bool]) {
    if !["LNT-10", "LNT-13", "LNT-14"].iter().any(|c| found.on(c)) {
        return;
    }
    let cx = &p.cx;
    let layouts = Layouts::new(cx);
    // Loops and methods of the library compare too, and nobody has written that.
    let mut written = HashSet::new();
    for (m, s) in cx.modules.iter().enumerate().filter(|x| chosen[x.0]) {
        comparisons(m as u32, s.tree, &mut written);
    }
    let mut all = Vec::new();
    for d in cx.all().filter(|d| chosen[cx.def(*d).module] && cx.def(*d).kind == DefKind::Fn && !cx.def(*d).derived && cx.def(*d).node.node(f::FN_BODY).is_some()) {
        let test = cx.def(d).node.list(f::FN_ATTRS).iter().any(|a| a.text(f::ATTR_NAME) == Some("test"));
        all.push((Instance::Fn(d, cx.generics(d).identity(&cx.types)), test));
    }
    for (i, c) in cx.closures.borrow().iter().enumerate().filter(|x| chosen[x.1.module] && !cx.def(x.1.owner).derived) {
        all.push((Instance::Closure(i as u32, cx.generics(c.owner).identity(&cx.types)), false));
    }
    for (inst, test) in all {
        let Ok(mut m) = lower(p, &layouts, &inst, false) else { continue };
        m.simplify();
        endless(found, &m, &inst, p);
        Flow::new(found, &m, p, test, &written).run();
    }
}

/// Where a module has comparisons.
fn comparisons(m: u32, n: &Node, out: &mut HashSet<(u32, u32, u32)>) {
    if n.kind == K::Binary && matches!(n.word(f::BINARY_OP), Some("eq" | "ne" | "lt" | "le" | "gt" | "ge")) {
        out.insert((m, n.span.start, n.span.end));
    }
    n.children().for_each(|c| comparisons(m, c, out));
}

/// Whether every way through a function goes through a call of itself.
fn endless(found: &Found, m: &Mir, inst: &Instance, p: &Program) {
    let Instance::Fn(own, _) = inst else { return };
    let itself = |t: &Term| matches!(t, Term::Call(c) if matches!(&c.callee, Callee::Direct(Instance::Fn(d, _)) if d == own));
    let mut seen = vec![false; m.blocks.len()];
    let mut open = vec![0 as Bb];
    seen[0] = true;
    let mut at = None;
    while let Some(b) = open.pop() {
        let block = &m.blocks[b as usize];
        if itself(&block.term) {
            at = at.or(Some(block.pos));
            continue;
        }
        if matches!(block.term, Term::Return | Term::Fail | Term::Trap(_)) {
            return;
        }
        for s in block.term.successors() {
            if !std::mem::replace(&mut seen[s as usize], true) {
                open.push(s);
            }
        }
    }
    if let Some(at) = at {
        let name = p.cx.def(*own).name;
        found.say("LNT-13", at.module as usize, Span { start: at.start, end: at.end }, format!("`{name}` calls itself here whatever it is given, so it never comes back"), Some("one way through it has to end without this call"), None);
    }
}

#[derive(Clone, PartialEq, Debug)]
enum Side {
    Local(Local),
    Number(i128),
}

/// What is known at one point.
#[derive(Clone, PartialEq, Debug, Default)]
struct State {
    values: BTreeMap<Local, Range>,
    /// A local that has the value of another one.
    same: BTreeMap<Local, Local>,
    /// The comparison that a `bool` is the result of.
    tests: BTreeMap<Local, (BinOp, Side, Side)>,
}

impl State {
    fn forget(&mut self, l: Local) {
        self.values.remove(&l);
        self.same.retain(|a, b| *a != l && *b != l);
        self.tests.retain(|a, (_, x, y)| *a != l && *x != Side::Local(l) && *y != Side::Local(l));
    }
    fn join(&mut self, other: &State, widen: bool) -> bool {
        let before = self.clone();
        self.values = self.values.iter().filter_map(|(l, a)| {
            let b = other.values.get(l)?;
            let all = (a.0.min(b.0), a.1.max(b.1));
            // A value that keeps growing can be anything.
            (!widen || all == *a).then_some((*l, all))
        }).collect();
        self.same.retain(|a, b| other.same.get(a) == Some(b));
        self.tests.retain(|a, t| other.tests.get(a) == Some(t));
        *self != before
    }
    /// The one whose value a local has.
    fn first(&self, mut l: Local) -> Local {
        while let Some(x) = self.same.get(&l) {
            l = *x;
        }
        l
    }
}

struct Flow<'f, 'p, 'a> {
    found: &'f Found<'p, 'a>,
    m: &'f Mir,
    p: &'f Program<'a>,
    /// Locals that something else can change, because they are lent or their address is taken.
    lent: HashSet<Local>,
    test: bool,
    /// Where comparisons stand in the text.
    written: &'f HashSet<(u32, u32, u32)>,
}

impl<'f, 'p, 'a> Flow<'f, 'p, 'a> {
    fn new(found: &'f Found<'p, 'a>, m: &'f Mir, p: &'f Program<'a>, test: bool, written: &'f HashSet<(u32, u32, u32)>) -> Self {
        let mut lent = HashSet::new();
        for b in &m.blocks {
            for s in &b.stmts {
                match &s.kind {
                    StmtKind::Assign(_, Rvalue::Ref(true, x) | Rvalue::Address(x) | Rvalue::Reborrow(x)) if !x.steps.iter().any(|s| s.0 == Proj::Deref) => drop(lent.insert(x.local)),
                    StmtKind::Asm(a) => lent.extend(a.operands.iter().filter_map(|o| o.output)),
                    _ => {}
                }
            }
        }
        Flow { found, m, p, lent, test, written }
    }

    fn int(&self, t: Ty) -> Option<Range> {
        Some(match &*self.p.cx.types.kind(self.p.cx.types.plain(t)) {
            TyKind::Int(i) => bounds(*i)?,
            TyKind::Bool => (0, 1),
            _ => return None,
        })
    }

    fn run(&self) {
        let n = self.m.blocks.len();
        let mut at: Vec<Option<State>> = vec![None; n];
        let mut rounds = vec![0u32; n];
        at[0] = Some(State::default());
        let mut open = vec![0usize];
        let mut steps = 0;
        while let Some(b) = open.pop() {
            steps += 1;
            if steps > 200 * n + 1000 {
                return;
            }
            let Some(state) = self.block(b, at[b].clone().expect("it was reached"), false) else { continue };
            for (to, s) in self.edges(b, state) {
                let changed = match &mut at[to] {
                    Some(old) => {
                        rounds[to] += 1;
                        old.join(&s, rounds[to] > 4)
                    }
                    none => {
                        *none = Some(s);
                        true
                    }
                };
                if changed && !open.contains(&to) {
                    open.push(to);
                }
            }
        }
        for (b, state) in at.iter().enumerate() {
            if let Some(s) = state {
                self.block(b, s.clone(), true);
            }
        }
    }

    fn side(&self, o: &Operand) -> Option<Side> {
        match o {
            Operand::Copy(p) | Operand::Move(p) if p.steps.is_empty() && !self.lent.contains(&p.local) => Some(Side::Local(p.local)),
            Operand::Const(Constant::Int(v), t) => {
                self.int(*t)?;
                Some(Side::Number(signed(*v)))
            }
            _ => None,
        }
    }

    fn range(&self, s: &State, o: &Operand) -> Option<Range> {
        match self.side(o) {
            Some(Side::Number(n)) => Some((n, n)),
            Some(Side::Local(l)) => s.values.get(&l).copied().or_else(|| self.int(self.m.locals[l as usize].ty)),
            None => match o {
                Operand::Copy(p) | Operand::Move(p) => self.int(p.ty(self.m)),
                Operand::Const(_, t) => self.int(*t),
            },
        }
    }

    /// Goes through a block. Returns what is known at its end, or nothing if that is never reached.
    fn block(&self, b: usize, mut s: State, speak: bool) -> Option<State> {
        let block = &self.m.blocks[b];
        for x in &block.stmts {
            if !self.stmt(&mut s, x, speak) {
                return None;
            }
        }
        if let (true, Term::Switch(o, cases, _)) = (speak, &block.term) {
            self.condition(&s, o, cases, block.pos);
        }
        Some(s)
    }

    /// Whether anything after the statement is reached.
    fn stmt(&self, s: &mut State, x: &Stmt, speak: bool) -> bool {
        match &x.kind {
            StmtKind::Assign(to, r) => {
                let known = match r {
                    Rvalue::Checked(op, a, b) => match self.calculate(s, *op, a, b, to.ty(self.m)) {
                        Err(why) => {
                            if speak {
                                self.traps(x.pos, &why);
                            }
                            return false;
                        }
                        Ok(v) => v,
                    },
                    Rvalue::Use(o) => self.range(s, o),
                    Rvalue::Binary(op, a, b) => self.compare(s, *op, a, b),
                    Rvalue::Convert(Convert::Int, o) => {
                        let (from, all) = (self.range(s, o), self.int(to.ty(self.m)));
                        from.zip(all).map(|(v, all)| if v.0 >= all.0 && v.1 <= all.1 { v } else { all })
                    }
                    Rvalue::Not(o) if self.int(to.ty(self.m)) == Some((0, 1)) => self.range(s, o).map(|v| (1 - v.1, 1 - v.0)),
                    _ => None,
                };
                if !to.steps.is_empty() {
                    return true;
                }
                let l = to.local;
                let (copy, test) = match r {
                    Rvalue::Use(o) => (match self.side(o) { Some(Side::Local(x)) if x != l => Some(s.first(x)), _ => None }, None),
                    Rvalue::Binary(op, a, b) if is_test(*op) => (None, self.side(a).zip(self.side(b)).map(|(a, b)| (*op, self.named(s, a), self.named(s, b)))),
                    _ => (None, None),
                };
                let test = test.or_else(|| copy.and_then(|c| s.tests.get(&c).cloned())).filter(|(_, a, b)| *a != Side::Local(l) && *b != Side::Local(l));
                s.forget(l);
                if self.lent.contains(&l) {
                    return true;
                }
                if let Some(v) = known.filter(|v| self.int(self.m.locals[l as usize].ty).is_some_and(|all| v.0 > all.0 || v.1 < all.1)) {
                    s.values.insert(l, v);
                }
                if let Some(c) = copy.filter(|c| *c != l) {
                    s.same.insert(l, c);
                }
                if let Some(t) = test {
                    s.tests.insert(l, t);
                }
                true
            }
            StmtKind::Overflowing { value, overflow, .. } => {
                s.forget(value.local);
                s.forget(overflow.local);
                true
            }
            StmtKind::Assert(o, trap) => {
                let v = self.range(s, o);
                // `assert(false)` and a hole say themselves what they do.
                let written = matches!(o, Operand::Const(..));
                if v == Some((0, 0)) {
                    if speak && !written && !(self.test && matches!(trap, Trap::Assert)) {
                        self.traps(x.pos, trap);
                    }
                    return false;
                }
                if let Some(Side::Local(l)) = self.side(o) {
                    return self.assume(s, l, true);
                }
                true
            }
            StmtKind::End(l) => {
                s.forget(*l);
                true
            }
            StmtKind::Asm(a) => {
                a.operands.iter().filter_map(|o| o.output).for_each(|l| s.forget(l));
                true
            }
            _ => true,
        }
    }

    fn named(&self, s: &State, x: Side) -> Side {
        if let Side::Local(l) = x { Side::Local(s.first(l)) } else { x }
    }

    fn compare(&self, s: &State, op: BinOp, a: &Operand, b: &Operand) -> Option<Range> {
        let ((a0, a1), (b0, b1)) = (self.range(s, a)?, self.range(s, b)?);
        let (yes, no) = match op {
            BinOp::Lt => (a1 < b0, a0 >= b1),
            BinOp::Le => (a1 <= b0, a0 > b1),
            BinOp::Gt => (a0 > b1, a1 <= b0),
            BinOp::Ge => (a0 >= b1, a1 < b0),
            BinOp::Eq => (a0 == a1 && b0 == b1 && a0 == b0, a1 < b0 || b1 < a0),
            BinOp::Ne => (a1 < b0 || b1 < a0, a0 == a1 && b0 == b1 && a0 == b0),
            BinOp::And if a0 >= 0 && b0 >= 0 => return Some((0, a1.min(b1))),
            _ => return None,
        };
        Some(if yes { (1, 1) } else if no { (0, 0) } else { (0, 1) })
    }

    /// The exact result, as far as it fits, or the reason why it never does.
    fn calculate(&self, s: &State, op: BinOp, a: &Operand, b: &Operand, ty: Ty) -> Result<Option<Range>, Trap> {
        let (Some(all), Some(x), Some(y)) = (self.int(ty), self.range(s, a), self.range(s, b)) else { return Ok(None) };
        let four = |f: fn(i128, i128) -> Option<i128>| -> Option<Range> {
            let v = [f(x.0, y.0)?, f(x.0, y.1)?, f(x.1, y.0)?, f(x.1, y.1)?];
            Some((*v.iter().min()?, *v.iter().max()?))
        };
        let exact = match op {
            BinOp::Add => four(i128::checked_add),
            BinOp::Sub => four(i128::checked_sub),
            BinOp::Mul => four(i128::checked_mul),
            BinOp::Div | BinOp::Rem if y == (0, 0) => return Err(Trap::DivideByZero),
            BinOp::Div if y.0 > 0 => four(i128::checked_div),
            BinOp::Rem if y.0 > 0 && x.0 >= 0 => Some((0, x.1.min(y.1 - 1))),
            BinOp::Shl | BinOp::Shr => {
                let width = width(all);
                if y.0 >= width || y.1 < 0 {
                    return Err(Trap::ShiftTooFar);
                }
                return Ok((op == BinOp::Shr && x.0 >= 0 && y.0 >= 0).then(|| (0, x.1 >> y.0)));
            }
            _ => None,
        };
        let Some(v) = exact else { return Ok(None) };
        if v.1 < all.0 || v.0 > all.1 {
            return Err(Trap::Overflow(op));
        }
        Ok(Some((v.0.max(all.0), v.1.min(all.1))))
    }

    /// Notes that a `bool` is true, or false. Returns whether that can be.
    fn assume(&self, s: &mut State, l: Local, yes: bool) -> bool {
        let truth = (yes as i128, yes as i128);
        if s.values.get(&l).is_some_and(|v| v.0 > truth.0 || v.1 < truth.1) {
            return false;
        }
        let test = s.tests.get(&l).cloned();
        s.values.insert(l, truth);
        let Some((op, a, b)) = test else { return true };
        let op = if yes { op } else { opposite(op) };
        let range = |s: &State, x: &Side| match x {
            Side::Number(n) => Some((*n, *n)),
            Side::Local(l) => s.values.get(l).copied().or_else(|| self.int(self.m.locals[*l as usize].ty)),
        };
        let (Some(mut x), Some(mut y)) = (range(s, &a), range(s, &b)) else { return true };
        match op {
            BinOp::Lt => (x.1, y.0) = (x.1.min(y.1.saturating_sub(1)), y.0.max(x.0.saturating_add(1))),
            BinOp::Le => (x.1, y.0) = (x.1.min(y.1), y.0.max(x.0)),
            BinOp::Gt => (x.0, y.1) = (x.0.max(y.0.saturating_add(1)), y.1.min(x.1.saturating_sub(1))),
            BinOp::Ge => (x.0, y.1) = (x.0.max(y.0), y.1.min(x.1)),
            BinOp::Eq => {
                let both = (x.0.max(y.0), x.1.min(y.1));
                (x, y) = (both, both);
            }
            _ => {
                if y.0 == y.1 {
                    if x.0 == y.0 { x.0 += 1 }
                    if x.1 == y.0 { x.1 -= 1 }
                }
            }
        }
        if x.0 > x.1 || y.0 > y.1 {
            return false;
        }
        for (side, v) in [(a, x), (b, y)] {
            if let Side::Local(l) = side {
                s.values.insert(l, v);
                // The copies have it too.
                let copies: Vec<Local> = s.same.keys().copied().filter(|c| s.first(*c) == l).collect();
                copies.into_iter().for_each(|c| { s.values.insert(c, v); });
            }
        }
        true
    }

    /// Where a block goes, with what is known there.
    fn edges(&self, b: usize, s: State) -> Vec<(usize, State)> {
        match &self.m.blocks[b].term {
            Term::Switch(o, cases, other) => {
                let side = self.side(o);
                let is_bool = |l: Local| self.int(self.m.locals[l as usize].ty) == Some((0, 1));
                let range = self.range(&s, o);
                let mut out = Vec::new();
                for (v, to) in cases {
                    let v = signed(*v);
                    if range.is_some_and(|r| v < r.0 || v > r.1) {
                        continue;
                    }
                    let mut t = s.clone();
                    let can = match side {
                        Some(Side::Local(l)) if is_bool(l) => self.assume(&mut t, l, v == 1),
                        Some(Side::Local(l)) => {
                            t.values.insert(l, (v, v));
                            true
                        }
                        _ => true,
                    };
                    if can {
                        out.push((*to as usize, t));
                    }
                }
                let mut t = s;
                let only = range.is_some_and(|r| r.0 == r.1 && cases.iter().any(|c| signed(c.0) == r.0));
                let can = !only && match side {
                    Some(Side::Local(l)) if is_bool(l) && cases.len() == 1 => self.assume(&mut t, l, cases[0].0 == 0),
                    _ => true,
                };
                if can {
                    out.push((*other as usize, t));
                }
                out
            }
            Term::Call(c) => {
                let mut out = Vec::new();
                if let Some(next) = c.next {
                    let mut t = s.clone();
                    t.forget(c.dest.local);
                    out.push((next as usize, t));
                }
                if let Some((place, to)) = &c.fail {
                    let mut t = s;
                    t.forget(place.local);
                    out.push((*to as usize, t));
                }
                out
            }
            t => t.successors().into_iter().map(|x| (x as usize, s.clone())).collect(),
        }
    }

    fn traps(&self, pos: Pos, why: &Trap) {
        let what = why.text();
        self.found.say("LNT-10", pos.module as usize, Span { start: pos.start, end: pos.end }, format!("this traps whenever it is reached: {what}"), None, None);
    }

    /// A comparison whose result is known before it is made.
    fn condition(&self, s: &State, o: &Operand, cases: &[(u128, Bb)], pos: Pos) {
        let Some(Side::Local(l)) = self.side(o) else { return };
        let (Some(v), Some((_, a, b))) = (self.range(s, o).filter(|v| v.0 == v.1 && *v != (0, 1)), s.tests.get(&l)) else { return };
        // Between two numbers, somebody has set a switch in a constant.
        if self.test || cases.len() != 1 || matches!((a, b), (Side::Number(_), Side::Number(_))) {
            return;
        }
        if !self.written.contains(&(pos.module, pos.start, pos.end)) {
            return;
        }
        let text = self.found.text(pos.module as usize, Span { start: pos.start, end: pos.end });
        let text = if text.contains('\n') || text.len() > 80 { "this".into() } else { format!("`{text}`") };
        let how = if v.0 == 1 { "always" } else { "never" };
        self.found.say("LNT-14", pos.module as usize, Span { start: pos.start, end: pos.end }, format!("{text} is {how} true here"), Some("what stands before it, or the type, has decided it already"), None);
    }
}

fn is_test(op: BinOp) -> bool {
    matches!(op, BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge)
}
fn opposite(op: BinOp) -> BinOp {
    match op {
        BinOp::Lt => BinOp::Ge,
        BinOp::Le => BinOp::Gt,
        BinOp::Gt => BinOp::Le,
        BinOp::Ge => BinOp::Lt,
        BinOp::Eq => BinOp::Ne,
        _ => BinOp::Eq,
    }
}

/// Constants are extended to 128 bits as their type does it, so the bits are the number.
fn signed(v: u128) -> i128 {
    v as i128
}
fn bounds(i: Int) -> Option<Range> {
    let bits = i.bits();
    Some(match (i.signed(), bits) {
        (true, 128) => (i128::MIN, i128::MAX),
        (true, n) => (-(1i128 << (n - 1)), (1i128 << (n - 1)) - 1),
        // Its larger half does not fit here.
        (false, 128) => return None,
        (false, 127) => (0, i128::MAX),
        (false, n) => (0, (1i128 << n) - 1),
    })
}
fn width(all: Range) -> i128 {
    let bits = 128 - all.1.leading_zeros();
    i128::from(if all.0 < 0 { bits + 1 } else { bits })
}
