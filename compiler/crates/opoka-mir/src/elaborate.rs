//! Decides what is destroyed (MEM-7, MEM-8). A graph as it is lowered destroys every local at the end
//! of its scope. Here those that have been moved out of are left alone, those that have been moved out
//! of on some paths get a flag that is kept at run time, and of a value that has lost a part, the
//! other parts are destroyed.

use crate::layout::Layouts;
use crate::mir::*;
use crate::paths::{solve, Paths, State};
use opoka_types::cx::DefKind;
use opoka_types::ty::{Ty, TyKind};
use rustc_hash::FxHashMap as HashMap;

pub fn elaborate(m: &mut Mir, layouts: &Layouts) {
    let mut paths = Paths::new(layouts, false);
    for b in &m.blocks {
        if let Term::Drop(p, _) = &b.term {
            paths.add(m, p);
        }
    }
    if paths.list.is_empty() {
        return;
    }
    // Only locals that something destroys matter.
    let watched: Vec<Local> = paths.list.iter().map(|p| p.place.local).collect();
    let mut moved = Vec::new();
    for b in &m.blocks {
        let mut look = |o: &Operand| {
            if let Operand::Move(p) = o {
                moved.push(p.clone());
            }
        };
        for s in &b.stmts {
            if let StmtKind::Assign(to, r) = &s.kind {
                Mir::reads(r).into_iter().for_each(&mut look);
                look(&Operand::Move(to.clone()));
            }
        }
        if let Term::Call(c) = &b.term {
            c.args.iter().for_each(&mut look);
            if let Callee::Pointer(o, _) | Callee::Callable(o, _) = &c.callee {
                look(o);
            }
            look(&Operand::Move(c.dest.clone()));
            if let Some((p, _)) = &c.fail {
                look(&Operand::Move(p.clone()));
            }
        }
    }
    for p in moved.iter().filter(|p| watched.contains(&p.local) && (p.steps.is_empty() || layouts.needs_drop(p.ty(m)))) {
        paths.add(m, p);
    }

    let at = solve(m, &paths);

    // Rewrite each `Drop` by what is known where it stands.
    let mut e = Rewriter { m, paths: &paths, flags: HashMap::default() };
    let count = e.m.blocks.len();
    for (b, state) in at.iter().enumerate().take(count) {
        let Term::Drop(p, next) = e.m.blocks[b].term.clone() else { continue };
        let Some(mut state) = state.clone() else { continue };
        let block = &e.m.blocks[b];
        for s in &block.stmts {
            paths.of_stmt(e.m, &s.kind, &mut |i, full| state.set(&paths, i, full));
        }
        if let Some(i) = paths.find(&p) {
            let pos = e.m.blocks[b].pos;
            let first = e.drop(&state, i, next, pos);
            e.m.blocks[b].term = Term::Goto(first);
        } else if !paths.needs_drop(p.ty(e.m)) {
            e.m.blocks[b].term = Term::Goto(next);
        }
    }
    let flags = std::mem::take(&mut e.flags);
    if !flags.is_empty() {
        keep_flags(m, &paths, &flags, count);
    }
    m.simplify();
}

struct Rewriter<'m, 'l, 'p, 'a> {
    m: &'m mut Mir,
    paths: &'l Paths<'l, 'p, 'a>,
    flags: HashMap<usize, Local>,
}

impl Rewriter<'_, '_, '_, '_> {
    fn block(&mut self, term: Term, pos: Pos) -> Bb {
        self.m.blocks.push(Block::new(term, pos));
        self.m.blocks.len() as Bb - 1
    }
    fn flag(&mut self, i: usize) -> Local {
        if let Some(&l) = self.flags.get(&i) {
            return l;
        }
        let ty = self.paths.layouts.cx.types.bool();
        self.m.locals.push(LocalDecl { ty, name: None, pos: Pos::default(), lasts: false });
        let l = self.m.locals.len() as Local - 1;
        self.flags.insert(i, l);
        l
    }

    /// Goes to `yes` if the path holds a value, and to `no` if not.
    fn when(&mut self, state: &State, i: usize, yes: Bb, no: Bb, pos: Pos) -> Bb {
        match (state.full[i], state.empty[i]) {
            (false, _) => no,
            (true, false) => yes,
            (true, true) => {
                let ty = self.paths.layouts.cx.types.bool();
                let flag = Operand::Copy(Place::of(self.flag(i)));
                debug_assert_eq!(flag_ty(self.m, &flag), Some(ty));
                self.block(Term::Switch(flag, vec![(0, no)], yes), pos)
            }
        }
    }

    /// Code that destroys what is left of a path and goes to `next`.
    fn drop(&mut self, state: &State, i: usize, next: Bb, pos: Pos) -> Bb {
        let below = self.paths.below(i);
        if below.iter().all(|k| !state.full[*k]) {
            return next;
        }
        let place = self.paths.list[i].place.clone();
        let whole = below.iter().all(|k| state.full[*k] && !state.empty[*k]);
        if whole || self.paths.list[i].children.is_empty() {
            let yes = self.block(Term::Drop(place, next), pos);
            return self.when(state, i, yes, next, pos);
        }
        // Part by part.
        let ty = place.ty(self.m);
        let cx = self.paths.layouts.cx;
        match &*cx.types.kind(ty) {
            TyKind::Adt(d, args) if cx.def(*d).kind == DefKind::Enum => {
                let u32_ = cx.types.int(opoka_types::ty::Int::U(32));
                let mut cases = Vec::new();
                for v in 0..cx.variants(*d).len() as u32 {
                    let base = place.then(Proj::Variant(v), ty);
                    let types = self.paths.layouts.field_types(*d, v, args);
                    cases.push((v as u128, self.fields(state, i, &base, &types, next, pos)));
                }
                self.m.locals.push(LocalDecl { ty: u32_, name: None, pos, lasts: false });
                let which = Place::of(self.m.locals.len() as Local - 1);
                let look = self.block(Term::Switch(Operand::Copy(which.clone()), cases, next), pos);
                self.m.blocks[look as usize].stmts.push(Stmt { kind: StmtKind::Assign(which, Rvalue::Variant(place)), pos });
                self.when(state, i, look, next, pos)
            }
            TyKind::Adt(d, args) => {
                let types = self.paths.layouts.field_types(*d, 0, args);
                self.fields(state, i, &place, &types, next, pos)
            }
            TyKind::Tuple(e) => self.fields(state, i, &place, &e.clone(), next, pos),
            TyKind::Closure(c, args) => {
                let captures = cx.closures.borrow()[*c as usize].captures.clone();
                let types: Vec<Ty> = captures.iter().map(|t| cx.norm(cx.types.subst(*t, args), &[])).collect();
                self.fields(state, i, &place, &types, next, pos)
            }
            _ => next,
        }
    }
    /// The parts of path `i`, the first one first. A part without a path of its own is there when the
    /// whole is.
    fn fields(&mut self, state: &State, i: usize, base: &Place, types: &[Ty], next: Bb, pos: Pos) -> Bb {
        let mut next = next;
        for (k, t) in types.iter().enumerate().rev() {
            let t = self.paths.layouts.cx.types.plain(*t);
            if !self.paths.needs_drop(t) {
                continue;
            }
            let part = base.then(Proj::Field(k as u32), t);
            next = match self.paths.find(&part) {
                Some(c) => self.drop(state, c, next, pos),
                None => {
                    let yes = self.block(Term::Drop(part, next), pos);
                    self.when(state, i, yes, next, pos)
                }
            };
        }
        next
    }
}

fn flag_ty(m: &Mir, o: &Operand) -> Option<Ty> {
    if let Operand::Copy(p) = o { Some(p.ty(m)) } else { None }
}

/// Keeps the flags up to date in the first `count` blocks, which are those of the function itself.
fn keep_flags(m: &mut Mir, paths: &Paths, flags: &HashMap<usize, Local>, count: usize) {
    let bool_ = paths.layouts.cx.types.bool();
    let set = |i: usize, full: bool, out: &mut Vec<Stmt>, pos: Pos| {
        for k in paths.below(i) {
            if let Some(&l) = flags.get(&k) {
                let v = Operand::Const(Constant::Int(full as u128), bool_);
                out.push(Stmt { kind: StmtKind::Assign(Place::of(l), Rvalue::Use(v)), pos });
            }
        }
    };
    let mut entries: Vec<(Bb, Vec<Stmt>)> = Vec::new();
    for b in 0..count {
        let block = std::mem::replace(&mut m.blocks[b], Block::new(Term::Unreachable, Pos::default()));
        let mut stmts = Vec::new();
        if b == 0 {
            // At the start, parameters hold values and everything else does not.
            for &i in flags.keys() {
                let p = &paths.list[i].place;
                let full = (1..=m.params as Local).contains(&p.local);
                if let Some(&l) = flags.get(&i) {
                    let v = Operand::Const(Constant::Int(full as u128), bool_);
                    stmts.push(Stmt { kind: StmtKind::Assign(Place::of(l), Rvalue::Use(v)), pos: block.pos });
                }
            }
            stmts.sort_by_key(|s| if let StmtKind::Assign(p, _) = &s.kind { p.local } else { 0 });
        }
        for s in block.stmts {
            let mut after = Vec::new();
            paths.of_stmt(m, &s.kind, &mut |i, full| set(i, full, &mut after, s.pos));
            stmts.push(s);
            stmts.extend(after);
        }
        let (term, pos, leaving) = (block.term, block.pos, block.leaving);
        paths.of_term(&term, &mut |i, full| set(i, full, &mut stmts, pos));
        for to in term.successors() {
            let mut before = Vec::new();
            paths.on_edge(&term, to, &mut |i, full| set(i, full, &mut before, pos));
            if !before.is_empty() {
                entries.push((to, before));
            }
        }
        m.blocks[b] = Block { stmts, term, pos, leaving };
    }
    // A call's successors have no other way in, so what the call made can be noted there.
    for (b, mut before) in entries {
        let block = &mut m.blocks[b as usize];
        before.append(&mut block.stmts);
        block.stmts = before;
    }
}
