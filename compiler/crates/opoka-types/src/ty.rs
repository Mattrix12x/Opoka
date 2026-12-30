//! Types. They are interned: equal types are the same number, so comparing them is cheap.

use rustc_hash::FxHashMap as HashMap;
use std::cell::RefCell;
use std::rc::Rc;

/// A type, by its place in [`Types`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct Ty(pub u32);

/// A declaration, by its place in the program's list.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct DefId(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Int {
    I(u8),
    U(u8),
    Isize,
    Usize,
}

impl Int {
    pub fn parse(name: &str) -> Option<Int> {
        match name {
            "isize" => return Some(Int::Isize),
            "usize" => return Some(Int::Usize),
            _ => {}
        }
        let digits = name.strip_prefix(['i', 'u'])?;
        let n: u8 = digits.parse().ok().filter(|n| (1..=128).contains(n))?;
        (n.to_string() == digits).then(|| if name.starts_with('i') { Int::I(n) } else { Int::U(n) })
    }
    /// The width in bits. Pointers have 64 bits on every target this version knows.
    pub fn bits(self) -> u32 {
        match self {
            Int::I(n) | Int::U(n) => n as u32,
            Int::Isize | Int::Usize => 64,
        }
    }
    pub fn signed(self) -> bool {
        matches!(self, Int::I(_) | Int::Isize)
    }
    pub fn unsigned(self) -> Int {
        match self {
            Int::I(n) => Int::U(n),
            Int::Isize => Int::Usize,
            other => other,
        }
    }
    /// The smallest and the largest value. The largest of `u128` does not fit an `i128`.
    pub fn min(self) -> i128 {
        if self.signed() { i128::MIN >> (128 - self.bits()) } else { 0 }
    }
    pub fn max(self) -> u128 {
        // `i1` has nothing above 0.
        u128::MAX.checked_shr(128 - self.bits() + self.signed() as u32).unwrap_or(0)
    }
    /// The low bits of a value, extended to 128 bits as this type does.
    pub fn wrap(self, value: u128) -> u128 {
        let unused = 128 - self.bits();
        let shifted = value << unused;
        if self.signed() { ((shifted as i128) >> unused) as u128 } else { shifted >> unused }
    }
    /// The size in bytes when stored (TYP-5).
    pub fn size(self) -> u64 {
        (self.bits() as u64).div_ceil(8).next_power_of_two()
    }
}

impl std::fmt::Display for Int {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Int::I(n) => write!(f, "i{n}"),
            Int::U(n) => write!(f, "u{n}"),
            Int::Isize => f.write_str("isize"),
            Int::Usize => f.write_str("usize"),
        }
    }
}

/// A compile-time number in a type, such as an array's length.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Const {
    Value(u64),
    Param(u32, Rc<str>),
    Error,
}

/// The effects of version 0.1, as bits (EFF-1).
pub const ALLOC: u8 = 1;
pub const BLOCK: u8 = 2;
pub const IO: u8 = 4;
pub const SUSPEND: u8 = 8;
pub const TRAP: u8 = 16;

/// A set of effects, some of which may be parameters.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct Effects {
    pub known: u8,
    /// Sorted by position, each once.
    pub params: Vec<(u32, Rc<str>)>,
    /// `effects [I]`: what the methods of these types do, or a call of them (EFF-21). Each has the name that the
    /// program wrote. `Cx::settled` finds out what this is once the type is known.
    pub of: Vec<(Ty, Rc<str>)>,
}

impl Effects {
    pub fn of(known: u8) -> Effects {
        Effects { known, ..Effects::default() }
    }
    pub fn add(&mut self, other: &Effects) {
        self.known |= other.known;
        for p in &other.params {
            if let Err(i) = self.params.binary_search(p) {
                self.params.insert(i, p.clone());
            }
        }
        for t in &other.of {
            if !self.of.iter().any(|x| x.0 == t.0) {
                self.of.push(t.clone());
            }
        }
    }
    /// The effects of `self` that `allowed` lacks.
    pub fn beyond(&self, allowed: &Effects) -> Effects {
        Effects {
            known: self.known & !allowed.known,
            params: self.params.iter().filter(|p| !allowed.params.contains(p)).cloned().collect(),
            of: self.of.iter().filter(|t| !allowed.of.iter().any(|x| x.0 == t.0)).cloned().collect(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.known == 0 && self.params.is_empty() && self.of.is_empty()
    }
    pub fn names(&self) -> Vec<String> {
        let known = [("alloc", ALLOC), ("block", BLOCK), ("io", IO), ("suspend", SUSPEND), ("trap", TRAP)];
        let mut out: Vec<String> = known.iter().filter(|k| self.known & k.1 != 0).map(|k| k.0.to_string()).collect();
        out.extend(self.of.iter().map(|t| t.1.to_string()).filter(|n| n == "Self"));
        out.extend(self.of.iter().map(|t| t.1.to_string()).filter(|n| n != "Self"));
        out.extend(self.params.iter().map(|p| p.1.to_string()));
        out
    }
}

impl std::fmt::Display for Effects {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "[{}]", self.names().join(", "))
    }
}

/// An argument for a generic parameter.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Arg {
    Ty(Ty),
    Const(Const),
    Effects(Effects),
}

impl Arg {
    pub fn ty(&self) -> Option<Ty> {
        if let Arg::Ty(t) = self { Some(*t) } else { None }
    }
}

/// The type of a function, a function pointer or a call signature in a bound.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct FnTy {
    pub params: Vec<Ty>,
    pub fails: Option<Ty>,
    pub effects: Effects,
    pub ret: Ty,
    pub c: bool,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum TyKind {
    /// Stands for a type that could not be determined; whatever uses it is not reported again.
    Error,
    Never,
    Bool,
    Char,
    Int(Int),
    Float(u8),
    Str,
    /// `()` is the tuple of nothing.
    Tuple(Vec<Ty>),
    Array(Ty, Const),
    Span(Ty),
    SpanMut(Ty),
    Ref(Ty),
    RefMut(Ty),
    Ptr(Ty),
    PtrMut(Ty),
    /// A struct, enum or union with its arguments.
    Adt(DefId, Vec<Arg>),
    /// A function pointer.
    Fn(Box<FnTy>),
    /// `&fn(..)`: a borrowed closure (TYP-28). It is not a borrow of a function pointer, because a
    /// closure need not be one; borrows of pointers and of closures coerce to it (TYP-3).
    Callable(Box<FnTy>),
    /// A closure expression, by its number, with the arguments of the function around it.
    Closure(u32, Vec<Arg>),
    Param(u32, Rc<str>),
    /// `Self.Item`: an associated type of a type that is not known yet.
    Proj(TraitRef, Rc<str>),
    Dyn(TraitRef),
    /// `static T` (TYP-29).
    Static(Ty),
}

/// A trait with its arguments. The first is the type that implements it. For `dyn` it is a tuple that says whether
/// the value is `Send` and `Sync` (`Types::marks`), which nothing else looks at.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct TraitRef {
    pub def: DefId,
    pub args: Vec<Arg>,
}

impl TraitRef {
    pub fn self_ty(&self) -> Ty {
        self.args[0].ty().expect("the first argument is the implementing type")
    }
}

/// How deep a type may be, and how many parts it may have, before code for it is refused.
const MOST_LEVELS: u32 = 100;
const MOST_PARTS: u32 = 10_000;

#[derive(Default)]
pub struct Types {
    kinds: RefCell<Vec<Rc<TyKind>>>,
    /// For each type, how deep it is and how many parts it has when it is written out.
    sizes: RefCell<Vec<(u32, u32)>>,
    ids: RefCell<HashMap<Rc<TyKind>, Ty>>,
}

/// What `Types::map` does with a list of effects.
fn map_effects(e: &Effects, f: &mut dyn FnMut(Ty) -> Ty, effects: &mut dyn FnMut(&Effects) -> Effects) -> Effects {
    let e = effects(e);
    Effects { of: e.of.iter().map(|(t, n)| (f(*t), n.clone())).collect(), ..e }
}

/// What `Types::map` does with an argument of a type.
fn map_arg(a: &Arg, f: &mut dyn FnMut(Ty) -> Ty, consts: &mut dyn FnMut(&Const) -> Const, effects: &mut dyn FnMut(&Effects) -> Effects) -> Arg {
    match a {
        Arg::Ty(t) => Arg::Ty(f(*t)),
        Arg::Const(c) => Arg::Const(consts(c)),
        Arg::Effects(e) => Arg::Effects(map_effects(e, f, effects)),
    }
}

impl Types {
    pub fn mk(&self, kind: TyKind) -> Ty {
        if let Some(&t) = self.ids.borrow().get(&kind) {
            return t;
        }
        let kind = Rc::new(kind);
        let size = self.measure(&kind);
        self.sizes.borrow_mut().push(size);
        let mut kinds = self.kinds.borrow_mut();
        let t = Ty(kinds.len() as u32);
        kinds.push(kind.clone());
        self.ids.borrow_mut().insert(kind, t);
        t
    }
    fn measure(&self, kind: &TyKind) -> (u32, u32) {
        use TyKind as K;
        let sizes = self.sizes.borrow();
        let (mut depth, mut size) = (0, 1u32);
        let mut add = |t: Ty| {
            let (d, s) = sizes[t.0 as usize];
            (depth, size) = (depth.max(d + 1), size.saturating_add(s));
        };
        match kind {
            K::Error | K::Never | K::Bool | K::Char | K::Int(_) | K::Float(_) | K::Str | K::Param(..) => {}
            K::Tuple(e) => e.iter().for_each(|t| add(*t)),
            K::Array(e, _) | K::Span(e) | K::SpanMut(e) | K::Ref(e) | K::RefMut(e) | K::Ptr(e) | K::PtrMut(e) | K::Static(e) => add(*e),
            K::Adt(_, a) | K::Closure(_, a) => a.iter().filter_map(Arg::ty).for_each(add),
            K::Proj(r, _) | K::Dyn(r) => r.args.iter().filter_map(Arg::ty).for_each(add),
            K::Fn(x) | K::Callable(x) => x.params.iter().copied().chain(x.fails).chain([x.ret]).for_each(add),
        }
        (depth, size)
    }
    /// Whether a type is so large that no program can want it. A function that calls itself with a larger type each time
    /// gets there (TYP-36). The limits are multiplied by `times`.
    pub fn is_huge(&self, t: Ty, times: u32) -> bool {
        let (depth, size) = self.sizes.borrow()[t.0 as usize];
        depth > MOST_LEVELS * times || size > MOST_PARTS * times
    }
    pub fn kind(&self, t: Ty) -> Rc<TyKind> {
        self.kinds.borrow()[t.0 as usize].clone()
    }
    pub fn error(&self) -> Ty {
        self.mk(TyKind::Error)
    }
    pub fn never(&self) -> Ty {
        self.mk(TyKind::Never)
    }
    pub fn unit(&self) -> Ty {
        self.mk(TyKind::Tuple(Vec::new()))
    }
    /// What stands for `+ Send` and `+ Sync` in the type of a trait object: so many times nothing.
    pub fn marks(&self, send: bool, sync: bool) -> Ty {
        self.mk(TyKind::Tuple(vec![self.unit(); send as usize + 2 * sync as usize]))
    }
    /// Whether what a trait object holds is `Send`, and whether it is `Sync`.
    pub fn marked(&self, object: &TraitRef) -> (bool, bool) {
        let n = if let TyKind::Tuple(e) = &*self.kind(object.self_ty()) { e.len() } else { 0 };
        (n & 1 != 0, n & 2 != 0)
    }
    pub fn bool(&self) -> Ty {
        self.mk(TyKind::Bool)
    }
    pub fn int(&self, i: Int) -> Ty {
        self.mk(TyKind::Int(i))
    }
    pub fn usize(&self) -> Ty {
        self.int(Int::Usize)
    }

    /// Rebuilds a type from its parts, each changed by `f`. The type itself is not passed to `f`.
    pub fn map(&self, t: Ty, f: &mut dyn FnMut(Ty) -> Ty, consts: &mut dyn FnMut(&Const) -> Const, effects: &mut dyn FnMut(&Effects) -> Effects) -> Ty {
        use TyKind as K;
        let kind = match &*self.kind(t) {
            K::Error | K::Never | K::Bool | K::Char | K::Int(_) | K::Float(_) | K::Str | K::Param(..) => return t,
            K::Tuple(e) => K::Tuple(e.iter().map(|t| f(*t)).collect()),
            K::Array(e, n) => K::Array(f(*e), consts(n)),
            K::Span(e) => K::Span(f(*e)),
            K::SpanMut(e) => K::SpanMut(f(*e)),
            K::Ref(e) => K::Ref(f(*e)),
            K::RefMut(e) => K::RefMut(f(*e)),
            K::Ptr(e) => K::Ptr(f(*e)),
            K::PtrMut(e) => K::PtrMut(f(*e)),
            K::Static(e) => K::Static(f(*e)),
            K::Adt(d, a) => K::Adt(*d, a.iter().map(|a| map_arg(a, f, consts, effects)).collect()),
            K::Closure(c, a) => K::Closure(*c, a.iter().map(|a| map_arg(a, f, consts, effects)).collect()),
            K::Proj(r, n) => K::Proj(TraitRef { def: r.def, args: r.args.iter().map(|a| map_arg(a, f, consts, effects)).collect() }, n.clone()),
            K::Dyn(r) => K::Dyn(TraitRef { def: r.def, args: r.args.iter().map(|a| map_arg(a, f, consts, effects)).collect() }),
            K::Fn(x) | K::Callable(x) => {
                let params = x.params.iter().map(|t| f(*t)).collect();
                let sig = Box::new(FnTy { params, fails: x.fails.map(&mut *f), effects: map_effects(&x.effects, f, effects), ret: f(x.ret), c: x.c });
                if matches!(&*self.kind(t), K::Fn(_)) { K::Fn(sig) } else { K::Callable(sig) }
            }
        };
        self.mk(kind)
    }

    /// Puts arguments in the place of parameters.
    pub fn subst(&self, t: Ty, args: &[Arg]) -> Ty {
        if args.is_empty() {
            return t;
        }
        if let TyKind::Param(i, _) = &*self.kind(t) {
            return args.get(*i as usize).and_then(Arg::ty).unwrap_or(t);
        }
        self.map(t, &mut |t| self.subst(t, args), &mut |c| subst_const(c, args), &mut |e| subst_effects(e, args))
    }
    pub fn subst_arg(&self, a: &Arg, args: &[Arg]) -> Arg {
        match a {
            Arg::Ty(t) => Arg::Ty(self.subst(*t, args)),
            Arg::Const(c) => Arg::Const(subst_const(c, args)),
            Arg::Effects(e) => Arg::Effects(self.subst_effects(e, args)),
        }
    }
    pub fn subst_fn(&self, f: &FnTy, args: &[Arg]) -> FnTy {
        FnTy {
            params: f.params.iter().map(|t| self.subst(*t, args)).collect(),
            fails: f.fails.map(|t| self.subst(t, args)),
            effects: self.subst_effects(&f.effects, args),
            ret: self.subst(f.ret, args),
            c: f.c,
        }
    }
    pub fn subst_effects(&self, e: &Effects, args: &[Arg]) -> Effects {
        let e = subst_effects(e, args);
        Effects { of: e.of.iter().map(|(t, n)| (self.subst(*t, args), n.clone())).collect(), ..e }
    }
    pub fn subst_trait(&self, t: &TraitRef, args: &[Arg]) -> TraitRef {
        TraitRef { def: t.def, args: t.args.iter().map(|a| self.subst_arg(a, args)).collect() }
    }

    /// Whether some part of a type, or the type itself, has a property.
    pub fn any(&self, t: Ty, test: &mut dyn FnMut(&TyKind) -> bool) -> bool {
        if test(&self.kind(t)) {
            return true;
        }
        let mut found = false;
        self.map(t, &mut |p| { found = found || self.any(p, test); p }, &mut Const::clone, &mut Effects::clone);
        found
    }
    pub fn has_error(&self, t: Ty) -> bool {
        self.any(t, &mut |k| matches!(k, TyKind::Error))
    }
    /// `static T` as `T`.
    pub fn plain(&self, t: Ty) -> Ty {
        if let TyKind::Static(inner) = &*self.kind(t) { *inner } else { t }
    }
}

pub fn subst_const(c: &Const, args: &[Arg]) -> Const {
    match c {
        Const::Param(i, _) => match args.get(*i as usize) {
            Some(Arg::Const(v)) => v.clone(),
            _ => c.clone(),
        },
        _ => c.clone(),
    }
}

/// The arguments for effect parameters. The types stay as they are.
fn subst_effects(e: &Effects, args: &[Arg]) -> Effects {
    let mut out = Effects { known: e.known, params: Vec::new(), of: e.of.clone() };
    for p in &e.params {
        match args.get(p.0 as usize) {
            Some(Arg::Effects(x)) => out.add(x),
            _ => out.add(&Effects { params: vec![p.clone()], ..Effects::default() }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integers_have_exact_ranges() {
        assert_eq!((Int::I(8).min(), Int::I(8).max()), (-128, 127));
        assert_eq!((Int::U(9).max(), Int::U(9).size()), (511, 2));
        assert_eq!((Int::U(128).max(), Int::I(128).min()), (u128::MAX, i128::MIN));
        assert_eq!(Int::I(8).wrap(200), (-56i128) as u128);
        assert_eq!((Int::parse("u7"), Int::parse("u07"), Int::parse("i129")), (Some(Int::U(7)), None, None));
    }

    #[test]
    fn equal_types_are_one_type() {
        let t = Types::default();
        let p = t.mk(TyKind::Param(0, "T".into()));
        let v = t.mk(TyKind::Span(p));
        assert_eq!(t.subst(v, &[Arg::Ty(t.bool())]), t.mk(TyKind::Span(t.bool())));
        assert!(t.any(v, &mut |k| matches!(k, TyKind::Param(..))) && !t.has_error(v));
    }
}
