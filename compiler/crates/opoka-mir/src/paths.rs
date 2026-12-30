//! Which places hold a value at each point of a function: by flow analysis, for each local and for
//! each part of one that is moved or destroyed on its own.

use crate::layout::Layouts;
use crate::mir::*;
use opoka_types::ty::Ty;
use rustc_hash::FxHashMap as HashMap;

/// A local or a part of one that is moved or destroyed on its own.
pub struct Path {
    pub place: Place,
    pub children: Vec<usize>,
}

#[derive(Clone, PartialEq)]
pub struct State {
    /// For each path, whether it may hold a value and whether it may hold none.
    pub full: Vec<bool>,
    pub empty: Vec<bool>,
}

pub struct Paths<'l, 'p, 'a> {
    pub layouts: &'l Layouts<'p, 'a>,
    /// Every local counts, not only those that something destroys.
    pub all: bool,
    /// Locals that can be read after their end, by `ensures`: parameters that are `Copy` or borrows
    /// (CTR-3).
    pub kept: Vec<Local>,
    pub list: Vec<Path>,
    by_key: HashMap<(Local, Vec<Proj>), usize>,
}

impl<'l, 'p, 'a> Paths<'l, 'p, 'a> {
    pub fn new(layouts: &'l Layouts<'p, 'a>, all: bool) -> Paths<'l, 'p, 'a> {
        Paths { layouts, all, kept: Vec::new(), list: Vec::new(), by_key: HashMap::default() }
    }
    pub fn needs_drop(&self, t: Ty) -> bool {
        self.layouts.needs_drop(t)
    }

    /// The path of a place, if it is made of fields only.
    fn key(p: &Place) -> Option<(Local, Vec<Proj>)> {
        let fields = p.steps.iter().all(|s| matches!(s.0, Proj::Field(_) | Proj::Variant(_)));
        fields.then(|| (p.local, p.steps.iter().map(|s| s.0.clone()).collect()))
    }
    pub fn find(&self, p: &Place) -> Option<usize> {
        self.by_key.get(&Self::key(p)?).copied()
    }
    pub fn add(&mut self, m: &Mir, p: &Place) {
        if Self::key(p).is_none() || !self.all && !self.needs_drop(m.locals[p.local as usize].ty) {
            return;
        }
        let mut parent = None;
        for k in 0..=p.steps.len() {
            let part = Place { local: p.local, steps: p.steps[..k].to_vec() };
            let key = Self::key(&part).expect("a part of a path is one");
            let i = match self.by_key.get(&key) {
                Some(&i) => i,
                None => {
                    let i = self.list.len();
                    self.list.push(Path { place: part, children: Vec::new() });
                    self.by_key.insert(key, i);
                    if let Some(q) = parent {
                        let q: usize = q;
                        self.list[q].children.push(i);
                    }
                    i
                }
            };
            parent = Some(i);
        }
    }
    pub fn below(&self, i: usize) -> Vec<usize> {
        let mut out = vec![i];
        let mut k = 0;
        while k < out.len() {
            out.extend(&self.list[out[k]].children);
            k += 1;
        }
        out
    }

    /// Calls `set` for each change of a statement: the path and whether it holds a value afterwards.
    pub fn of_stmt(&self, m: &Mir, s: &StmtKind, set: &mut dyn FnMut(usize, bool)) {
        match s {
            StmtKind::Assign(to, r) => {
                for o in Mir::reads(r) {
                    self.of_operand(o, set);
                }
                // A look at a value that stays where it is makes no second owner.
                let peek = !self.all && matches!(r, Rvalue::Use(Operand::Copy(_))) && self.needs_drop(to.ty(m));
                if let (Some(i), false) = (self.find(to), peek) {
                    set(i, true);
                }
            }
            StmtKind::Overflowing { value, overflow, .. } => {
                for i in [self.find(value), self.find(overflow)].into_iter().flatten() {
                    set(i, true);
                }
            }
            StmtKind::AtomicStore(..) | StmtKind::VolatileStore(..) | StmtKind::Fence(..) | StmtKind::CopyMemory { .. } | StmtKind::FillMemory { .. } => s.operands().into_iter().for_each(|o| self.of_operand(o, set)),
            StmtKind::Watch(l, _) => {
                if let Some(i) = self.find(&Place::of(*l)) {
                    set(i, true);
                }
            }
            StmtKind::Asm(a) => {
                s.operands().into_iter().for_each(|o| self.of_operand(o, set));
                for i in a.operands.iter().filter_map(|o| self.find(&Place::of(o.output?))) {
                    set(i, true);
                }
            }
            StmtKind::Open(p, _) if self.all => {
                if let Some(i) = self.find(p) {
                    set(i, false);
                }
            }
            StmtKind::End(l) if !self.kept.contains(l) => {
                if let Some(i) = self.find(&Place::of(*l)) {
                    set(i, false);
                }
            }
            _ => {}
        }
    }
    fn of_operand(&self, o: &Operand, set: &mut dyn FnMut(usize, bool)) {
        if let Operand::Move(p) = o
            && let Some(i) = self.find(p) {
                set(i, false);
            }
    }
    /// What happens before a block is left.
    pub fn of_term(&self, t: &Term, set: &mut dyn FnMut(usize, bool)) {
        match t {
            Term::Call(c) => {
                c.args.iter().for_each(|a| self.of_operand(a, set));
                if let Callee::Pointer(o, _) | Callee::Callable(o, _) = &c.callee {
                    self.of_operand(o, set);
                }
            }
            Term::Drop(p, _) => {
                if let Some(i) = self.find(p) {
                    set(i, false);
                }
            }
            Term::Trap(Trap::Message(o)) => self.of_operand(o, set),
            _ => {}
        }
    }
    /// What a call has made when it goes on at `to`.
    pub fn on_edge(&self, t: &Term, to: Bb, set: &mut dyn FnMut(usize, bool)) {
        let Term::Call(c) = t else { return };
        let made = if c.next == Some(to) { Some(&c.dest) } else { c.fail.as_ref().filter(|f| f.1 == to).map(|f| &f.0) };
        if let Some(i) = made.and_then(|p| self.find(p)) {
            set(i, true);
        }
    }
}

impl State {
    pub fn set(&mut self, paths: &Paths, i: usize, full: bool) {
        for k in paths.below(i) {
            self.full[k] = full;
            self.empty[k] = !full;
        }
    }
    pub fn join(&mut self, other: &State) -> bool {
        let mut changed = false;
        for (a, b) in self.full.iter_mut().zip(&other.full).chain(self.empty.iter_mut().zip(&other.empty)) {
            changed |= *b && !*a;
            *a |= *b;
        }
        changed
    }
}

/// What each path may hold at the start of each block, or `None` for a block that nothing leads to.
pub fn solve(m: &Mir, paths: &Paths) -> Vec<Option<State>> {
    let n = paths.list.len();
    let mut at: Vec<Option<State>> = vec![None; m.blocks.len()];
    let mut first = State { full: vec![false; n], empty: vec![true; n] };
    for (i, p) in paths.list.iter().enumerate() {
        if p.place.steps.is_empty() && (1..=m.params as Local).contains(&p.place.local) {
            first.set(paths, i, true);
        }
    }
    at[0] = Some(first);
    let mut work = vec![0 as Bb];
    while let Some(b) = work.pop() {
        let mut state = at[b as usize].clone().expect("reached");
        let block = &m.blocks[b as usize];
        for s in &block.stmts {
            paths.of_stmt(m, &s.kind, &mut |i, full| state.set(paths, i, full));
        }
        paths.of_term(&block.term, &mut |i, full| state.set(paths, i, full));
        for to in block.term.successors() {
            let mut next = state.clone();
            paths.on_edge(&block.term, to, &mut |i, full| next.set(paths, i, full));
            let known = &mut at[to as usize];
            let changed = match known {
                Some(k) => k.join(&next),
                None => {
                    *known = Some(next);
                    true
                }
            };
            if changed && !work.contains(&to) {
                work.push(to);
            }
        }
    }
    at
}
