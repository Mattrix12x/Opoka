//! What holds a value and what does not: uses of places that have none (MEM-5), moves that are not
//! allowed (MEM-3), and linear values that nothing consumes (TYP-31, TYP-32).

use crate::{Checker, Through};
use opoka_diag::{Fix, Grade, Replacement};
use opoka_mir::mir::*;
use opoka_mir::paths::{solve, Paths, State};
use opoka_types::cx::DefKind;
use opoka_types::ty::{Arg, TraitRef, Ty, TyKind, SUSPEND};
use rustc_hash::FxHashSet as HashSet;

struct Moves<'m, 'c, 'p, 'a> {
    c: &'m Checker<'c, 'p, 'a>,
    paths: Paths<'c, 'p, 'a>,
    /// Where each path is moved from.
    moved: Vec<(usize, Pos)>,
    reported: HashSet<usize>,
    /// The locals that have been reported as being there while the task waits.
    held: HashSet<usize>,
}

/// Checks a function. Returns the blocks whose `Drop` finds nothing to destroy.
pub(crate) fn check(c: &Checker) -> HashSet<Bb> {
    let m = c.mir;
    let mut paths = Paths::new(c.layouts, true);
    let readable = |t: Ty| c.cx.is_copy(t, &c.known.env) || matches!(&*c.kind(t), TyKind::RefMut(_) | TyKind::SpanMut(_));
    paths.kept = (1..=m.params as Local).filter(|l| readable(m.locals[*l as usize].ty)).collect();
    for l in 0..m.locals.len() {
        paths.add(m, &Place::of(l as Local));
    }
    let mut moved: Vec<(Place, Pos)> = Vec::new();
    // What a pattern takes apart is gone as well.
    let mut opened: Vec<(Place, Pos)> = Vec::new();
    for b in &m.blocks {
        for s in &b.stmts {
            if let StmtKind::Open(p, _) = &s.kind {
                opened.push((p.clone(), s.pos));
            }
            if let StmtKind::Assign(to, r) = &s.kind {
                moved.extend(Mir::reads(r).into_iter().filter_map(|o| if let Operand::Move(p) = o { Some((p.clone(), s.pos)) } else { None }));
                paths.add(m, to);
            }
        }
        if let Term::Call(x) = &b.term {
            moved.extend(x.args.iter().filter_map(|o| if let Operand::Move(p) = o { Some((p.clone(), b.pos)) } else { None }));
            paths.add(m, &x.dest);
        }
    }
    moved.iter().for_each(|x| paths.add(m, &x.0));
    let moved = moved.into_iter().chain(opened).filter_map(|(p, pos)| Some((paths.find(&p)?, pos))).collect();
    let at = solve(m, &paths);
    let mut me = Moves { c, paths, moved, reported: HashSet::default(), held: HashSet::default() };
    let mut gone = HashSet::default();
    for (b, state) in at.into_iter().enumerate() {
        let Some(mut state) = state else { continue };
        let block = &m.blocks[b];
        for s in &block.stmts {
            me.stmt(&state, s);
            me.paths.of_stmt(m, &s.kind, &mut |i, full| state.set(&me.paths, i, full));
        }
        if let Term::Drop(p, _) = &block.term
            && let Some(i) = me.paths.find(p)
            && me.paths.below(i).iter().all(|k| !state.full[*k])
        {
            gone.insert(b as Bb);
        }
        me.term(&state, block);
    }
    gone
}

impl Moves<'_, '_, '_, '_> {
    fn stmt(&mut self, state: &State, s: &Stmt) {
        let pos = s.pos;
        match &s.kind {
            StmtKind::Assign(to, r) => {
                self.operands(state, Mir::reads(r).into_iter(), pos);
                if let Rvalue::Ref(_, p) | Rvalue::Reborrow(p) | Rvalue::Address(p) | Rvalue::Variant(p) = r {
                    self.ready(state, p, pos);
                }
                self.target(state, to, pos);
            }
            StmtKind::Open(p, variant) => self.opened(state, p, *variant, pos),
            other => other.operands().into_iter().for_each(|o| self.operand(state, o, pos)),
        }
    }

    fn term(&mut self, state: &State, b: &Block) {
        match &b.term {
            Term::Switch(o, ..) | Term::Trap(Trap::Message(o)) => self.operand(state, o, b.pos),
            Term::Call(c) => {
                if let Callee::Pointer(o, _) | Callee::Callable(o, _) = &c.callee {
                    self.operand(state, o, b.pos);
                }
                let state = self.operands(state, c.args.iter(), b.pos);
                self.target(&state, &c.dest, b.pos);
                self.waiting(&state, &c.callee, b.pos);
            }
            Term::Drop(p, _) => self.dropped(state, p, b),
            _ => {}
        }
    }

    /// The operands of one operation, the first one first: what one of them moves is not there for the
    /// next. Returns what is there after them.
    fn operands<'o>(&mut self, state: &State, list: impl Iterator<Item = &'o Operand>, pos: Pos) -> State {
        let before = state;
        let mut state = state.clone();
        for o in list {
            if let Operand::Copy(p) | Operand::Move(p) = o
                && self.missing(before, p).is_none()
                && let Some(i) = self.missing(&state, p)
            {
                if self.reported.insert(i) {
                    let place = self.paths.list[i].place.clone();
                    self.c.report("MEM-5", pos, format!("{} is moved by this, and then used by it again", self.c.quoted(&place)), self.keeping(&place));
                }
                continue;
            }
            self.operand(&state, o, pos);
            if let Operand::Move(p) = o
                && let Some(i) = self.paths.find(p)
            {
                state.set(&self.paths, i, false);
            }
        }
        state
    }
    fn operand(&mut self, state: &State, o: &Operand, pos: Pos) {
        match o {
            Operand::Copy(p) => self.ready(state, p, pos),
            Operand::Move(p) => {
                self.ready(state, p, pos);
                self.movable(p, pos);
            }
            Operand::Const(..) => {}
        }
    }

    /// The path that keeps a place from being used: one that may hold no value.
    fn missing(&self, state: &State, p: &Place) -> Option<usize> {
        let mut last = None;
        for k in 0..=p.steps.len() {
            let part = Place { local: p.local, steps: p.steps[..k].to_vec() };
            let Some(i) = self.paths.find(&part) else { break };
            if state.empty[i] {
                return Some(i);
            }
            last = Some((k, i));
        }
        let (k, i) = last?;
        // What is behind a pointer needs the pointer, and a value needs all its parts.
        let whole = k == p.steps.len() || matches!(p.steps[k].0, Proj::Deref | Proj::Index(_));
        if whole { self.paths.below(i).into_iter().find(|j| state.empty[*j]) } else { None }
    }

    fn ready(&mut self, state: &State, p: &Place, pos: Pos) {
        let Some(i) = self.missing(state, p) else { return };
        if !self.reported.insert(i) {
            return;
        }
        let c = self.c;
        let place = self.paths.list[i].place.clone();
        let (name, used) = (c.quoted(&place), c.quoted(p));
        // The move that is nearest before this in the text, or any at all in a loop.
        let related: Vec<usize> = self.paths.below(i).into_iter().chain((0..self.paths.list.len()).filter(|j| self.paths.below(*j).contains(&i))).collect();
        let moves = self.moved.iter().filter(|(j, _)| related.contains(j)).map(|x| x.1);
        let (before, mut after): (Vec<Pos>, Vec<Pos>) = moves.partition(|x| x.start < pos.start);
        if before.is_empty() && !self.outlives_round(p.local, pos) {
            after.clear();
        }
        let sometimes = if state.full[i] { " on some of the ways here" } else { "" };
        let whole = if name == used || state.empty[self.paths.find(&Place::of(p.local)).unwrap_or(i)] { String::new() } else { format!(", so {used} is not whole") };
        let (message, hint) = match (before.last(), after.first()) {
            (Some(at), _) => (format!("{name} has been moved{sometimes}, at {}{whole}", c.at(*at)), self.keeping(&place)),
            (None, Some(at)) if at.start == pos.start => (format!("{name} is moved here in every round of the loop, and holds nothing after the first"), self.keeping(&place)),
            (None, Some(at)) => (format!("{name} has been moved in an earlier round of the loop, at {}{whole}", c.at(*at)), self.keeping(&place)),
            (None, None) => (format!("{name} has no value yet{sometimes}"), Some("give it a value on every way to this place, or when it is declared".into())),
        };
        c.report("MEM-5", pos, message, hint);
    }
    /// Whether a place in the text is in a loop, and the variable was there before the loop: then an earlier round can
    /// have moved it.
    fn outlives_round(&self, local: Local, pos: Pos) -> bool {
        let m = self.c.mir;
        let reached = |from: Vec<Bb>| {
            let mut seen = vec![false; m.blocks.len()];
            let mut open = from;
            while let Some(b) = open.pop() {
                if !std::mem::replace(&mut seen[b as usize], true) {
                    open.extend(m.blocks[b as usize].term.successors());
                }
            }
            seen
        };
        let next = |b: Bb| reached(m.blocks[b as usize].term.successors());
        let all = 0..m.blocks.len() as Bb;
        let in_text = |b: &Bb| m.blocks[*b as usize].pos == pos || m.blocks[*b as usize].stmts.iter().any(|s| s.pos == pos);
        let Some((here, after)) = all.clone().filter(in_text).map(|b| (b, next(b))).find(|(b, after)| after[*b as usize]) else { return false };
        let round: Vec<Bb> = all.filter(|b| after[*b as usize] && next(*b)[here as usize]).collect();
        let first = round.iter().flat_map(|b| &m.blocks[*b as usize].stmts).map(|s| s.pos.start).filter(|x| *x > 0).min();
        first.is_some_and(|x| m.locals[local as usize].pos.start < x)
    }
    fn keeping(&self, p: &Place) -> Option<String> {
        let name = self.c.place_name(p);
        if name.contains('`') || name.starts_with("a temporary") {
            return None;
        }
        Some(format!("lend it with `&{name}` where it only has to be looked at, or give away a clone"))
    }

    /// A value is stored into a part of something that has to be there.
    fn target(&mut self, state: &State, to: &Place, pos: Pos) {
        for k in 0..to.steps.len() {
            let part = Place { local: to.local, steps: to.steps[..k].to_vec() };
            let Some(i) = self.paths.find(&part) else { return };
            let pointer = matches!(to.steps[k].0, Proj::Deref | Proj::Index(_));
            if state.empty[i] || pointer {
                return self.ready(state, &part, pos);
            }
        }
    }

    /// Whether a value may be moved out of a place (MEM-3).
    fn movable(&mut self, p: &Place, pos: Pos) {
        let c = self.c;
        let ty = p.ty(c.mir);
        let name = c.quoted(p);
        for (before, step) in c.steps(p) {
            let (what, hint) = match (c.through(before, step), step) {
                (Some(Through::Raw), _) if c.library() => return,
                (Some(Through::Raw), _) => ("a static", "a static keeps its value; clone it, or borrow it"),
                (Some(Through::Owned), _) => ("a `Box`", "`let value = box.into_inner();` gives the whole value and frees the box, and then its parts can be moved"),
                (Some(_), Proj::Index(_)) => ("a view", "`core.mem.replace` puts another value in its place; or borrow or clone it"),
                (Some(_), _) => ("what a borrow refers to", "`core.mem.replace` puts another value in its place, `take()` of an `Option` leaves `none`; or borrow or clone it"),
                (None, Proj::Index(_)) => ("an array", "`core.mem.replace` puts another value in its place; or borrow or clone it"),
                (None, Proj::Field(_)) if c.implements_drop(before).is_some() => {
                    let owner = c.cx.show(before);
                    return c.report("MEM-3", pos, format!("{name} cannot be moved out of a `{owner}`, because `{owner}` implements `Drop` and needs all its parts"), Some("`core.mem.replace` puts another value in its place".into()));
                }
                _ => continue,
            };
            c.report("MEM-3", pos, format!("{name} is a `{}`, which would be moved out of {what}", c.cx.show(ty)), Some(hint.into()));
            // `*b` for all that is in a box of one's own.
            let written = c.cx.modules[c.module].text.get(pos.start as usize..pos.end as usize).and_then(|t| t.strip_prefix('*'));
            let whole = written.filter(|t| t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
            if let (Some(Through::Owned), Some(b), Some(p)) = (c.through(before, step), whole, c.cx.problems.borrow_mut().last_mut()) {
                let replace = vec![Replacement { start: pos.start as usize, end: pos.end as usize, text: format!("{b}.into_inner()") }];
                p.diagnostic.fixes.push(Fix { title: format!("write `{b}.into_inner()`"), grade: Grade::Auto, replace });
                return;
            }
            // A copy is what most other languages would make here.
            let clones = c.cx.lang("Clone").is_some_and(|def| c.cx.prove(&TraitRef { def, args: vec![Arg::Ty(c.cx.types.plain(ty))] }, &c.known.env).is_some());
            let written = c.cx.modules[c.module].text.get(pos.start as usize..pos.end as usize);
            let place = |t: &str| t.chars().all(|c| c.is_ascii_alphanumeric() || "_.[]*".contains(c)) && t.ends_with(|c: char| c != '.');
            if let Some(text) = written.filter(|t| clones && !c.library() && place(t))
                && let Some(p) = c.cx.problems.borrow_mut().last_mut() {
                    let new = if text.starts_with('*') { format!("({text}).clone()") } else { format!("{text}.clone()") };
                    let replace = vec![Replacement { start: pos.start as usize, end: pos.end as usize, text: new.clone() }];
                    p.diagnostic.fixes.push(Fix { title: format!("write `{new}`"), grade: Grade::Auto, replace });
                }
            return;
        }
    }

    // ---- values over a pause ----

    /// While a task waits, nothing may be there that others wait for without letting it go on (CON-26).
    fn waiting(&mut self, state: &State, callee: &Callee, pos: Pos) {
        let c = self.c;
        let suspends = match callee {
            Callee::Direct(i) => opoka_mir::suspends(c.cx, i),
            Callee::Foreign(_) => false,
            Callee::Virtual(_, f) | Callee::Pointer(_, f) | Callee::Callable(_, f) | Callee::Abstract(_, f) => f.effects.known & SUSPEND != 0,
        };
        if !suspends || c.library() {
            return;
        }
        for l in 0..c.mir.locals.len() {
            let place = Place::of(l as Local);
            let Some(i) = self.paths.find(&place).filter(|i| state.full[*i] && !self.held.contains(i)) else { continue };
            let Some((t, reason)) = c.cx.must_end(c.mir.locals[l].ty) else { continue };
            self.held.insert(i);
            let shown = c.cx.show(t);
            let (what, hint) = match c.local_name(l as Local) {
                Some(name) => {
                    let has = if t == c.cx.types.plain(c.mir.locals[l].ty) { "is" } else { "holds" };
                    (format!("`{name}` {has} a `{shown}`, which is still there while the task waits here: {reason}"), format!("end it before, with `let _ = {name};`, or give it a block of its own"))
                }
                None => (format!("a `{shown}` without a name is still there while the task waits here, because it lasts until the end of the statement: {reason}"), "take what is needed out of it in a statement of its own, before this one".to_string()),
            };
            c.report("CON-26", pos, what, Some(hint));
        }
    }

    // ---- linear values ----

    /// The parts of a value of a type, by variant.
    fn parts(&self, t: Ty) -> Vec<(Option<u32>, Vec<Ty>)> {
        let cx = self.c.cx;
        match &*self.c.kind(t) {
            TyKind::Tuple(e) => vec![(None, e.clone())],
            TyKind::Closure(c, args) => vec![(None, cx.closures.borrow()[*c as usize].captures.iter().map(|t| cx.types.subst(*t, args)).collect())],
            TyKind::Adt(d, args) => {
                let is_enum = cx.def(*d).kind == DefKind::Enum;
                (0..cx.variants(*d).len() as u32).map(|v| (is_enum.then_some(v), cx.fields(*d, v, args).into_iter().map(|f| f.ty).collect())).collect()
            }
            _ => Vec::new(),
        }
    }
    fn part(&self, p: &Place, variant: Option<u32>, k: usize, ty: Ty) -> Place {
        let base = match variant {
            Some(v) => p.then(Proj::Variant(v), p.ty(self.c.mir)),
            None => p.clone(),
        };
        base.then(Proj::Field(k as u32), self.c.cx.types.plain(ty))
    }

    /// The linear value that a path still holds, if there is one: itself, or the part that is left.
    fn owes(&self, state: &State, p: &Place) -> Option<Place> {
        if let Some(i) = self.paths.find(p)
            && !state.full[i]
        {
            return None;
        }
        let t = p.ty(self.c.mir);
        if !self.c.is_linear(t) {
            return None;
        }
        let declared = matches!(&*self.c.kind(t), TyKind::Adt(d, _) if self.c.cx.is_linear_type(*d));
        let parts = self.parts(t);
        if declared || parts.is_empty() || self.paths.find(p).is_none() {
            return Some(p.clone());
        }
        parts.iter().find_map(|(v, types)| types.iter().enumerate().find_map(|(k, t)| {
            let part = self.part(p, *v, k, *t);
            if !self.c.is_linear(*t) { None } else if self.paths.find(&part).is_some() { self.owes(state, &part) } else { Some(p.clone()) }
        }))
    }

    fn dropped(&mut self, state: &State, p: &Place, b: &Block) {
        let Some(left) = self.owes(state, p) else { return };
        let c = self.c;
        let key = self.paths.find(&left).unwrap_or(usize::MAX) + (b.leaving as usize) * self.paths.list.len();
        if !self.reported.insert(self.paths.list.len() + key.min(usize::MAX / 2)) {
            return;
        }
        let (name, shown) = (c.quoted(&left), c.cx.show(left.ty(c.mir)));
        let made = c.mir.locals[left.local as usize].pos;
        let ends = matches!(&b.term, Term::Drop(_, next) if matches!(c.mir.blocks[*next as usize].stmts.first(), Some(Stmt { kind: StmtKind::End(l), .. }) if *l == p.local));
        let whole = c.local_name(left.local).filter(|_| left.steps.is_empty());
        let calls = whole.map(|name| c.cx.consumers(left.ty(c.mir), name)).unwrap_or_default();
        let hint = match calls.as_slice() {
            [first, rest @ ..] if rest.len() < 3 => {
                let every = if b.leaving && !first.starts_with("try ") { format!("; `defer {{ {first}; }}` does it on every way out") } else { String::new() };
                format!("consume it with `{}`{every}", calls.join("` or `"))
            }
            _ => "move it into a function that takes it, return it, or take it apart with a pattern".to_string(),
        };
        let hint = Some(hint);
        if !ends {
            let message = format!("this would lose the value in {name}, and a `{shown}` is linear: it has to be consumed");
            c.report("TYP-31", b.pos, message, hint);
        } else if b.leaving {
            c.report("TYP-32", b.pos, format!("{name} has not been consumed when this leaves its scope, and a `{shown}` is linear"), hint);
        } else if c.local_name(left.local).is_some() {
            c.report("TYP-31", made, format!("{name} is not consumed before its scope ends at {}, and a `{shown}` is linear", c.at(b.pos)), hint);
        } else {
            c.report("TYP-31", made, format!("nothing consumes this `{shown}`, which is linear"), hint);
        }
    }

    /// A pattern takes a linear value apart, and has to take every linear part of it.
    fn opened(&mut self, state: &State, p: &Place, variant: u32, pos: Pos) {
        let c = self.c;
        let types = self.parts(p.ty(c.mir)).into_iter().find(|x| x.0.is_none_or(|v| v == variant));
        let Some((v, types)) = types else { return };
        for (k, t) in types.iter().enumerate().filter(|x| c.is_linear(*x.1)) {
            let part = self.part(p, v, k, *t);
            if self.paths.find(&part).is_none() || self.owes(state, &part).is_some() {
                c.report("TYP-31", pos, format!("this pattern leaves {}, which is linear and has to be consumed", c.quoted(&part)), Some("give it a name in the pattern, and consume that".into()));
            }
        }
    }
}
