//! What everything that makes a function's graph needs: blocks, locals, operands, and scopes that
//! end their locals on every way out (MEM-7 to MEM-9).

use crate::layout::Layouts;
use crate::mir::*;
use opoka_types::cx::{Cx, Generics, Pred, Proof};
use opoka_types::hir;
use opoka_types::ty::*;
use std::rc::Rc;

/// Something that this version of the compiler cannot translate.
#[derive(Clone, Debug)]
pub struct Unsupported {
    pub pos: Pos,
    pub message: String,
}

pub(crate) enum Entry<'b> {
    Local(Local),
    Defer(&'b hir::Block),
}

pub(crate) struct Scope<'b> {
    pub entries: Vec<(Entry<'b>, [Option<Bb>; 2])>,
}

pub(crate) struct LoopTarget {
    pub id: hir::LoopId,
    pub next: Bb,
    pub done: Bb,
    /// How many scopes are open around it.
    pub depth: usize,
}

/// Where a failing call goes.
#[derive(Clone)]
pub(crate) enum Failure {
    /// Out of the function.
    Out,
    /// To a handler: its block, the place of the error, and the scopes around it.
    Handler(Bb, Place, usize),
}

/// Ways out of a function.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Exit {
    Return = 0,
    Fail = 1,
}

pub struct Builder<'p, 'a, 'b> {
    pub layouts: &'p Layouts<'p, 'a>,
    pub cx: &'p Cx<'a>,
    /// The generic arguments, and what is known about them if they are parameters themselves.
    pub args: Vec<Arg>,
    pub env: Rc<Vec<Pred>>,
    /// Whether every type is known, so that methods can be chosen.
    pub concrete: bool,
    pub mir: Mir,
    pub at: Bb,
    pub pos: Pos,
    pub module: u32,
    pub(crate) scopes: Vec<Scope<'b>>,
    pub(crate) loops: Vec<LoopTarget>,
    pub(crate) failure: Failure,
    pub(crate) exits: [Bb; 2],
    pub vars: Vec<Option<Place>>,
    /// The parameters that types can mention, in a function that is looked at before its arguments are
    /// known.
    pub generics: Rc<Generics<'a>>,
    /// The names of the variables of the function.
    pub names: Vec<(String, Ty)>,
    /// Whether what is written now is for a jump out of scopes.
    pub leaving: bool,
    pub unsupported: Option<Unsupported>,
    /// What the processor has for this function, beyond what it has for the whole build.
    pub features: opoka_target::Features,
}

impl<'p, 'a, 'b> Builder<'p, 'a, 'b> {
    pub fn new(layouts: &'p Layouts<'p, 'a>, name: String, args: Vec<Arg>, env: Rc<Vec<Pred>>, concrete: bool, module: u32) -> Self {
        let empty = || Block::new(Term::Unreachable, Pos::default());
        Builder {
            layouts,
            cx: layouts.cx,
            args,
            env,
            concrete,
            mir: Mir { name, locals: Vec::new(), params: 0, error: None, counters: Vec::new(), blocks: vec![empty(), empty(), empty()] },
            generics: Rc::new(Generics { params: Vec::new(), own: 0 }),
            names: Vec::new(),
            leaving: false,
            at: 0,
            pos: Pos::default(),
            module,
            scopes: vec![Scope { entries: Vec::new() }],
            loops: Vec::new(),
            failure: Failure::Out,
            exits: [1, 2],
            vars: Vec::new(),
            unsupported: None,
            features: Default::default(),
        }
    }

    /// Finishes the graph: the two ways out get their ends.
    pub fn finish(mut self) -> Result<Mir, Unsupported> {
        if let Some(u) = self.unsupported {
            return Err(u);
        }
        self.mir.blocks[self.exits[1] as usize].term = Term::Fail;
        self.mir.simplify();
        Ok(self.mir)
    }

    pub fn give_up(&mut self, message: impl Into<String>) {
        if self.unsupported.is_none() {
            self.unsupported = Some(Unsupported { pos: self.pos, message: message.into() });
        }
    }

    // ---- types ----

    pub fn kind(&self, t: Ty) -> Rc<TyKind> {
        self.cx.types.kind(t)
    }
    /// A type of the program with this function's arguments put in, without `static`.
    pub fn ty(&self, t: Ty) -> Ty {
        self.cx.types.plain(self.cx.norm(self.cx.types.subst(t, &self.args), &self.env))
    }
    pub fn subst_args(&self, args: &[Arg]) -> Vec<Arg> {
        args.iter()
            .map(|a| match self.cx.types.subst_arg(a, &self.args) {
                Arg::Ty(t) => Arg::Ty(self.cx.norm(t, &self.env)),
                a => a,
            })
            .collect()
    }
    pub fn subst_trait(&self, r: &TraitRef) -> TraitRef {
        TraitRef { def: r.def, args: self.subst_args(&r.args) }
    }
    pub fn is_copy(&self, t: Ty) -> bool {
        self.cx.is_copy(t, &self.env)
    }
    /// Whether the end of a value is an event: something destroys it, or it is linear and must not
    /// end like this.
    pub fn needs_drop(&self, t: Ty) -> bool {
        if self.concrete {
            return self.layouts.needs_drop(t);
        }
        self.cx.is_linear(t, &self.generics) || self.layouts.needs_drop(t) && !self.is_copy(t)
    }
    pub fn mk(&self, k: TyKind) -> Ty {
        self.cx.types.mk(k)
    }
    pub fn bool(&self) -> Ty {
        self.cx.types.bool()
    }
    pub fn usize(&self) -> Ty {
        self.cx.types.usize()
    }
    pub fn unit(&self) -> Ty {
        self.cx.types.unit()
    }
    pub fn bytes(&self) -> Ty {
        self.mk(TyKind::Ptr(self.cx.types.int(Int::U(8))))
    }
    pub fn field_ty(&self, t: Ty, variant: u32, i: u32) -> Ty {
        let out = match &*self.kind(t) {
            TyKind::Tuple(e) => e[i as usize],
            TyKind::Adt(d, args) => self.cx.fields(*d, variant, args)[i as usize].ty,
            TyKind::Closure(c, args) => self.cx.types.subst(self.cx.closures.borrow()[*c as usize].captures[i as usize], args),
            _ => self.cx.types.error(),
        };
        self.cx.types.plain(self.cx.norm(out, &self.env))
    }
    /// What `*x` is.
    pub fn target_ty(&self, t: Ty) -> Ty {
        let out = match &*self.kind(t) {
            TyKind::Ref(e) | TyKind::RefMut(e) | TyKind::Ptr(e) | TyKind::PtrMut(e) => *e,
            TyKind::Adt(_, args) => args[0].ty().expect("a Box has a type argument"),
            _ => self.cx.types.error(),
        };
        self.cx.types.plain(out)
    }

    // ---- blocks ----

    pub fn block(&mut self) -> Bb {
        self.mir.blocks.push(Block { leaving: self.leaving, ..Block::new(Term::Unreachable, self.pos) });
        self.mir.blocks.len() as Bb - 1
    }
    /// Ends the current block. What is added next is in a block that nothing leads to, until another
    /// one is started.
    pub fn end(&mut self, term: Term) {
        let b = &mut self.mir.blocks[self.at as usize];
        b.term = term;
        b.pos = self.pos;
        b.leaving = self.leaving;
        self.at = self.block();
    }
    pub fn start(&mut self, b: Bb) {
        self.at = b;
    }
    pub fn goto(&mut self, b: Bb) {
        self.end(Term::Goto(b));
    }
    pub fn push(&mut self, kind: StmtKind) {
        let pos = self.pos;
        self.mir.blocks[self.at as usize].stmts.push(Stmt { kind, pos });
    }
    pub fn assign(&mut self, to: Place, r: Rvalue) {
        self.push(StmtKind::Assign(to, r));
    }
    /// Goes to one of two new blocks by a condition, and starts the first.
    pub fn branch(&mut self, cond: Operand) -> (Bb, Bb) {
        let (yes, no) = (self.block(), self.block());
        self.end(Term::Switch(cond, vec![(0, no)], yes));
        self.start(yes);
        (yes, no)
    }

    // ---- locals and operands ----

    pub fn local(&mut self, ty: Ty, name: Option<&str>) -> Local {
        self.mir.locals.push(LocalDecl { ty, name: name.map(String::from), pos: self.pos, lasts: false });
        self.mir.locals.len() as Local - 1
    }
    /// A temporary, which ends with the innermost scope.
    pub fn temp(&mut self, ty: Ty) -> Place {
        let l = self.local(ty, None);
        self.schedule(l);
        Place::of(l)
    }
    pub fn schedule(&mut self, l: Local) {
        self.scopes.last_mut().expect("a scope is open").entries.push((Entry::Local(l), [None; 2]));
    }
    /// The value of a place: a copy if its type allows that, and otherwise the value itself.
    pub fn take(&self, p: Place) -> Operand {
        if self.is_copy(p.ty(&self.mir)) { Operand::Copy(p) } else { Operand::Move(p) }
    }
    /// A number, by its low bits: the one of an `i1` is -1.
    pub fn int(&self, v: u128, ty: Ty) -> Operand {
        let v = crate::layout::int_of(&self.kind(self.cx.types.plain(ty))).map_or(v, |i| i.wrap(v));
        Operand::Const(Constant::Int(v), ty)
    }
    pub fn size(&self, v: u64) -> Operand {
        self.int(v as u128, self.usize())
    }
    pub fn text(&self, s: &str) -> Operand {
        Operand::Const(Constant::Str(s.into()), self.mk(TyKind::Str))
    }
    pub fn operand_ty(&self, o: &Operand) -> Ty {
        match o {
            Operand::Copy(p) | Operand::Move(p) => p.ty(&self.mir),
            Operand::Const(_, t) => *t,
        }
    }
    /// An rvalue in a temporary, to be used once or as a `Copy` value.
    pub fn value(&mut self, r: Rvalue, ty: Ty) -> Operand {
        let p = self.temp(ty);
        self.assign(p.clone(), r);
        self.take(p)
    }
    pub fn binary(&mut self, op: BinOp, a: Operand, b: Operand, ty: Ty) -> Operand {
        self.value(Rvalue::Binary(op, a, b), ty)
    }
    pub fn compare(&mut self, op: BinOp, a: Operand, b: Operand) -> Operand {
        let ty = self.bool();
        self.value(Rvalue::Binary(op, a, b), ty)
    }
    /// A place that holds the operand.
    pub fn hold(&mut self, o: Operand) -> Place {
        match o {
            Operand::Copy(p) | Operand::Move(p) => p,
            Operand::Const(..) => {
                let ty = self.operand_ty(&o);
                let p = self.temp(ty);
                self.assign(p.clone(), Rvalue::Use(o));
                p
            }
        }
    }
    pub fn assert(&mut self, cond: Operand, trap: Trap) {
        self.push(StmtKind::Assert(cond, trap));
    }

    // ---- calls ----

    pub fn call(&mut self, callee: Callee, args: Vec<Operand>, dest: Place) {
        let next = self.block();
        self.end(Term::Call(Box::new(Call { callee, args, dest, next: Some(next), fail: None })));
        self.start(next);
    }
    pub fn call_value(&mut self, callee: Callee, args: Vec<Operand>, ret: Ty) -> Operand {
        let p = self.temp(ret);
        self.call(callee, args, p.clone());
        self.take(p)
    }
    /// A function of the library that the language calls, by its path.
    pub fn library(&self, path: &str, args: Vec<Arg>) -> Instance {
        let parts: Vec<&str> = path.split('.').collect();
        match self.cx.absolute(&parts) {
            Some((opoka_types::cx::Res::Def(d), used)) if used == parts.len() => Instance::Fn(d, args),
            _ => panic!("the library has no `{path}`"),
        }
    }

    /// What a method of a trait is for a type.
    pub fn method(&self, r: &TraitRef, m: DefId, own: Vec<Arg>) -> Callee {
        let name = self.cx.def(m).name;
        let me = self.cx.types.plain(r.self_ty());
        let full = || r.args.iter().cloned().chain(own.iter().cloned()).collect::<Vec<_>>();
        let signature = || {
            let s = self.cx.types.subst_fn(&self.cx.sig(m).ty, &full());
            Box::new(FnTy { params: s.params.iter().map(|t| self.cx.norm(*t, &self.env)).collect(), ret: self.cx.norm(s.ret, &self.env), ..s })
        };
        if let TyKind::Dyn(_) = &*self.kind(me) {
            return Callee::Virtual(self.slot(r.def, me, m), signature());
        }
        match self.cx.prove(r, &self.env) {
            Some(Proof::Impl(i, args)) => match self.cx.def(i).members.iter().find(|x| self.cx.def(**x).name == name) {
                Some(&found) => Callee::Direct(Instance::Fn(found, args.into_iter().chain(own).collect())),
                None => Callee::Direct(Instance::Fn(m, full())),
            },
            Some(Proof::Builtin) => Callee::Direct(self.provided(m, me, own.clone(), full())),
            _ => Callee::Abstract(Some((m, full())), signature()),
        }
    }
    /// A method that no implementation declares. The comparisons of tuples and the like are the
    /// trait's default methods; those of numbers are single operations.
    fn provided(&self, m: DefId, me: Ty, own: Vec<Arg>, full: Vec<Arg>) -> Instance {
        let number = matches!(&*self.kind(me), TyKind::Int(_) | TyKind::Float(_) | TyKind::Char | TyKind::Bool);
        let has_body = self.cx.def(m).node.node(opoka_tree::field::FN_BODY).is_some();
        if has_body && !number { Instance::Fn(m, full) } else { Instance::Provided(m, me, own) }
    }

    /// The methods of a trait object, in the order of its table, with the trait of each.
    pub fn slots(&self, object: Ty) -> Vec<(TraitRef, DefId)> {
        let TyKind::Dyn(r) = &*self.kind(object) else { return Vec::new() };
        let me = TraitRef { def: r.def, args: std::iter::once(Arg::Ty(object)).chain(r.args[1..].iter().cloned()).collect() };
        let mut traits = self.cx.supertraits(&me);
        traits.insert(0, me);
        let mut out = Vec::new();
        for t in traits {
            out.extend(self.cx.def(t.def).members.iter().filter(|m| self.cx.def(**m).kind == opoka_types::cx::DefKind::Fn).map(|m| (t.clone(), *m)));
        }
        out
    }
    fn slot(&self, _: DefId, object: Ty, m: DefId) -> u32 {
        self.slots(object).iter().position(|s| s.1 == m).expect("the method belongs to the object's traits") as u32
    }

    // ---- scopes ----

    pub fn open(&mut self) {
        self.scopes.push(Scope { entries: Vec::new() });
    }
}
