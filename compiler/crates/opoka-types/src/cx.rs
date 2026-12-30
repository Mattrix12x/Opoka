//! The program as a whole: its declarations, what names refer to, and signatures. Each is computed
//! when it is first asked for and then kept, so a body is checked against signatures alone.

use crate::check::Hole;
use crate::hir::Body;
use crate::ty::*;
use crate::Program;
use opoka_diag::{Diagnostic, Fix, Grade, Replacement};
use opoka_syntax::decl::name_of;
use opoka_syntax::tree::{byte_literal, takes_callables, EFFECTS};
use opoka_target::Build;
use opoka_tree::{field as f, Kind, Node, Span, Value};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::rc::{Rc, Weak};
use Kind as K;
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};

/// A module to be checked.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub path: &'a str,
    pub text: &'a str,
    pub tree: &'a Node,
    /// What its `@derive` attributes write ([`opoka_syntax::derive`]).
    pub derived: Option<&'a Node>,
    /// Part of the library: its problems are the compiler's own.
    pub library: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DefKind {
    Fn,
    Struct,
    Enum,
    Union,
    Trait,
    Impl,
    Alias,
    Const,
    Static,
    AssocType,
    Extern,
}

pub struct Def<'a> {
    pub kind: DefKind,
    pub name: &'a str,
    pub module: usize,
    pub node: &'a Node,
    /// The impl, trait or `extern` block that a member is in.
    pub parent: Option<DefId>,
    pub members: Vec<DefId>,
    /// Written by `@derive`.
    pub derived: bool,
}

/// What a path refers to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Res {
    Def(DefId),
    Module(usize),
    Prim(Ty),
    /// `trap` and `assert`
    Trap,
    Assert,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GKind {
    Type,
    Const,
    Effect,
}

#[derive(Debug)]
pub struct GParam<'a> {
    pub name: Rc<str>,
    pub kind: GKind,
    pub reference: bool,
    pub linear: bool,
    pub node: Option<&'a Node>,
}

#[derive(Debug, Default)]
pub struct Generics<'a> {
    pub params: Vec<GParam<'a>>,
    /// Where the declaration's own parameters start, after those of its impl or trait.
    pub own: usize,
}

impl Generics<'_> {
    /// Each parameter as the argument for itself.
    pub fn identity(&self, types: &Types) -> Vec<Arg> {
        self.params.iter().enumerate().map(|(i, p)| param_arg(types, i, p)).collect()
    }
}

/// Stands for an argument that nothing has said yet. Such a parameter belongs to no declaration.
pub const OPEN: u32 = u32::MAX;

/// Notes what a parameter stands for, if nothing else has been found for it.
fn learned(found: &mut [Option<Arg>], i: u32, a: Arg) -> bool {
    match found.get_mut(i as usize) {
        Some(Some(old)) => *old == a,
        Some(slot) => {
            *slot = Some(a);
            true
        }
        None => false,
    }
}

pub fn param_arg(types: &Types, i: usize, p: &GParam) -> Arg {
    match p.kind {
        GKind::Type => Arg::Ty(types.mk(TyKind::Param(i as u32, p.name.clone()))),
        GKind::Const => Arg::Const(Const::Param(i as u32, p.name.clone())),
        GKind::Effect => Arg::Effects(Effects { params: vec![(i as u32, p.name.clone())], ..Effects::default() }),
    }
}

/// Something that is known about a type parameter.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Pred {
    Trait(TraitRef),
    /// `F: Fn(..) -> ..`, with how it is called.
    Call(Ty, CallKind, FnTy),
    /// `I.Item = T`: which type an associated type is (TYP-53).
    Equal(TraitRef, Rc<str>, Ty),
    /// The parameter at this position may stand for a type that borrows (TYP-30).
    Ref(u32),
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum CallKind {
    Fn,
    FnMut,
    FnOnce,
}
impl std::fmt::Display for CallKind {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            CallKind::Fn => "Fn",
            CallKind::FnMut => "FnMut",
            CallKind::FnOnce => "FnOnce",
        })
    }
}

/// Where types are written: what `Self` and the type parameters are.
#[derive(Clone)]
pub struct Scope<'a> {
    pub module: usize,
    pub generics: Rc<Generics<'a>>,
    pub self_ty: Option<Ty>,
    /// The trait or impl around it.
    pub block: Option<DefId>,
    /// The declaration whose bounds hold there.
    pub owner: DefId,
}

/// Arguments that are written behind the name of a type or a trait. Whether they are what its bounds ask for is known
/// only when all implementations are.
pub struct Written {
    module: usize,
    at: Span,
    owner: DefId,
    of: DefId,
    args: Vec<Arg>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Receiver {
    Value,
    Ref,
    RefMut,
}

#[derive(Debug)]
pub struct Sig {
    pub receiver: Option<Receiver>,
    /// The parameters' names, `self` included.
    pub names: Vec<String>,
    pub ty: FnTy,
    pub is_unsafe: bool,
    /// A function of C that takes more than its parameters (FFI-7).
    pub variadic: bool,
}

/// What a value may borrow from: parameters by position, and for each whether the clause names what it
/// refers to, as `*p` does (MEM-18).
pub type Clause = Vec<(u32, bool)>;

/// The dependence clauses of a function or a closure.
#[derive(Clone, Debug, Default)]
pub struct Clauses {
    pub ret: Option<Clause>,
    /// What may be stored behind each parameter (MEM-24).
    pub params: Vec<Clause>,
}

impl Clauses {
    /// Reads the clauses of a function or a closure whose parameters have these names.
    pub fn read(params: &[Node], ret: Option<&Node>, names: &[String]) -> Clauses {
        let clause = |n: Option<&Node>| {
            let n = n?;
            let named = |field, behind: bool| n.texts(field).iter().filter_map(move |x| Some((names.iter().position(|y| y == x)? as u32, behind)));
            Some(named(f::DEPS_NAMES, false).chain(named(f::DEPS_THROUGH, true)).collect())
        };
        let of = |p: &Node| clause(p.node(if p.kind == K::ParamSelf { f::PARAM_SELF_DEPS } else { f::PARAM_DEPS })).unwrap_or_default();
        Clauses { ret: clause(ret), params: params.iter().filter(|p| p.kind != K::ParamMore).map(of).collect() }
    }
}

#[derive(Debug, Clone)]
pub struct Field {
    pub name: String,
    pub ty: Ty,
    pub public: bool,
    /// `internal`: whether the package can use it (MOD-12).
    pub internal: bool,
}

#[derive(Debug)]
pub struct Variant {
    pub name: String,
    pub fields: Vec<Field>,
    /// The payload has no names.
    pub positional: bool,
}

#[derive(Debug)]
pub struct Header {
    pub trait_ref: Option<TraitRef>,
    pub self_ty: Ty,
}

/// How a type is laid out, when an attribute says so (MEM-33 to MEM-36).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Layout {
    C,
    Packed,
    Bits(Int),
    Tag(Int),
}

/// Why a type implements a trait.
#[derive(Clone, Debug)]
pub enum Proof {
    /// A bound says so.
    Bound,
    Impl(DefId, Vec<Arg>),
    /// A rule of the language.
    Builtin,
}

#[derive(Clone)]
pub struct Problem {
    pub module: usize,
    pub diagnostic: Diagnostic,
}

/// A closure expression: a type of its own, with the signature that calls see.
#[derive(Clone, Debug)]
pub struct Closure {
    pub owner: DefId,
    pub module: usize,
    pub ty: FnTy,
    pub captures: Vec<Ty>,
    pub kind: CallKind,
    pub clauses: Clauses,
    pub body: Option<Rc<crate::hir::Body>>,
}

/// A feature of the language that this version of the compiler does not translate yet.
pub const UNSUPPORTED: &str = "LIMIT";

type Cache<K, V> = RefCell<HashMap<K, V>>;

/// What decides whether a type is `Send` or `Sync`.
enum Parts {
    /// Each of these has to be.
    All(Vec<TraitRef>),
    Never,
    /// An implementation, or a bound.
    Elsewhere,
}

pub struct Cx<'a> {
    /// The types that are being looked at for `Send` and `Sync`.
    sending: RefCell<Vec<TraitRef>>,
    /// The traits whose methods may do what each implementation says (EFF-21).
    varying: OnceCell<Vec<DefId>>,
    /// What the program is for.
    pub build: Build,
    pub types: Types,
    pub modules: Vec<Source<'a>>,
    pub defs: Vec<Def<'a>>,
    paths: HashMap<String, usize>,
    names: Vec<HashMap<&'a str, DefId>>,
    imports: Vec<HashMap<&'a str, Vec<String>>>,
    lang: HashMap<&'static str, DefId>,
    impls: RefCell<Option<Rc<Impls>>>,
    written: RefCell<Vec<Written>>,
    /// The names of types and of numbers in types that are being followed, to notice a circle.
    following: RefCell<Vec<DefId>>,
    /// The traits of which it is being found out whether there are objects of them.
    objects: RefCell<Vec<DefId>>,
    endless: OnceCell<HashSet<DefId>>,
    pub problems: RefCell<Vec<Problem>>,
    pub closures: RefCell<Vec<Closure>>,
    /// The words of items that did not parse. What they would have declared is not known.
    broken: HashSet<&'a str>,
    generics: Cache<DefId, Rc<Generics<'a>>>,
    preds: Cache<DefId, Rc<Vec<Pred>>>,
    sigs: Cache<DefId, Rc<Sig>>,
    variants: Cache<DefId, Rc<Vec<Variant>>>,
    /// Whether an argument of a type can say more than is asked for.
    covariance: Cache<(DefId, usize), bool>,
    headers: Cache<DefId, Rc<Header>>,
    /// Where the lines of each module start, once something has asked.
    lines: Vec<OnceCell<Vec<u32>>>,
    pub(crate) bodies: Cache<DefId, Option<Rc<Body>>>,
    pub holes: RefCell<Vec<Hole>>,
    /// An expression whose type somebody wants to know, by its module and its place, and that type once a body has
    /// been checked, with the declaration that it is in. It is there even if it does not fit where it stands.
    pub wanted: Cell<Option<(usize, Span)>>,
    pub seen: Cell<Option<(Ty, DefId)>>,
    /// Calculates constants that take more than arithmetic on numbers, for types that need them.
    pub evaluator: Cell<Option<Evaluator>>,
    /// The constants that types needed, with their values. One that is being calculated has none, and
    /// neither has one that has been reported.
    values: Cache<DefId, Const>,
    /// Those that are being calculated, until one is found to need itself.
    evaluating: RefCell<Vec<DefId>>,
    /// Which modules use which others, and where a `use` says so (MOD-6).
    links: RefCell<BTreeMap<(usize, usize), Option<Span>>>,
    pub(crate) me: OnceCell<Weak<Cx<'a>>>,
}

/// Calculates the value of a constant of type `usize`, or says why it has none.
pub type Evaluator = for<'x> fn(&Program<'x>, DefId) -> Result<u64, String>;

#[derive(Default)]
struct Impls {
    of_trait: HashMap<DefId, Vec<DefId>>,
    /// The members of inherent impls, by name.
    inherent: HashMap<String, Vec<(DefId, DefId)>>,
    /// The members of traits, by name.
    traits: HashMap<String, Vec<(DefId, DefId)>>,
}

/// The library items that the language itself refers to.
const LANG: [(&str, &str); 57] = [
    ("Option", "core.option.Option"), ("Result", "core.result.Result"), ("Range", "core.range.Range"), ("Span", "core.span.Span"),
    ("SpanMut", "core.span.SpanMut"), ("Ptr", "core.ptr.Ptr"), ("PtrMut", "core.ptr.PtrMut"), ("Copy", "core.marker.Copy"),
    ("Send", "core.marker.Send"), ("Sync", "core.marker.Sync"), ("Clone", "core.clone.Clone"), ("Drop", "core.ops.Drop"),
    ("PartialEq", "core.cmp.PartialEq"), ("Eq", "core.cmp.Eq"), ("PartialOrd", "core.cmp.PartialOrd"), ("Ord", "core.cmp.Ord"),
    ("Ordering", "core.cmp.Ordering"), ("Hash", "core.hash.Hash"), ("Hasher", "core.hash.Hasher"), ("Format", "core.fmt.Format"),
    ("Args", "core.fmt.Args"), ("Formatter", "core.fmt.Formatter"), ("Spec", "core.fmt.Spec"), ("Default", "core.default.Default"),
    ("Iterator", "core.iter.Iterator"), ("DoubleEndedIterator", "core.iter.DoubleEndedIterator"), ("ExactSizeIterator", "core.iter.ExactSizeIterator"), ("IntoIterator", "core.iter.IntoIterator"), ("Index", "core.ops.Index"), ("Number", "core.num.Number"), ("Simd", "core.simd.Simd"), ("SimdMask", "core.simd.Mask"), ("SimdArithmetic", "core.simd.Arithmetic"), ("SimdBitwise", "core.simd.Bitwise"), ("IndexMut", "core.ops.IndexMut"), ("IndexRange", "core.ops.IndexRange"),
    ("Deref", "core.ops.Deref"), ("DerefMut", "core.ops.DerefMut"), ("Allocator", "core.alloc.Allocator"), ("Global", "alloc.global.Global"),
    ("Box", "alloc.boxed.Box"), ("Vec", "alloc.vec.Vec"), ("String", "alloc.string.String"), ("Fn", "core.ops.Fn"), ("FnMut", "core.ops.FnMut"),
    ("FnOnce", "core.ops.FnOnce"), ("Interior", "core.cell.Interior"), ("Atomic", "core.sync.Atomic"), ("AtomicOrdering", "core.sync.Ordering"), ("Volatile", "core.mem.Volatile"), ("ManuallyDrop", "core.mem.ManuallyDrop"),
    ("TrapReport", "core.trap.TrapReport"), ("InterruptFrame", "core.arch.InterruptFrame"), ("CStr", "core.c.CStr"), ("Encode", "alloc.codec.Encode"), ("Decode", "alloc.codec.Decode"), ("ForeignFn", "core.c.Function"),
];
/// Those of the library `alloc` that need no import. The library `core` stands below it and does not see them.
const ALLOCATED: [&str; 3] = ["Box", "String", "Vec"];
/// Those that need no import (MOD-9).
const PRELUDE: [&str; 23] = [
    "Option", "Result", "Span", "SpanMut", "Copy", "Clone", "Drop", "PartialEq", "Eq", "PartialOrd", "Ord", "Hash", "Format", "Default",
    "Send", "Sync", "Fn", "FnMut", "FnOnce", "Iterator", "IntoIterator", "DoubleEndedIterator", "ExactSizeIterator",
];

impl<'a> Cx<'a> {
    pub fn new(modules: Vec<Source<'a>>, build: Build) -> Cx<'a> {
        let mut cx = Cx {
            build,
            types: Types::default(),
            paths: modules.iter().enumerate().map(|(i, m)| (m.path.to_string(), i)).collect(),
            names: modules.iter().map(|_| HashMap::default()).collect(),
            imports: modules.iter().map(|_| HashMap::default()).collect(),
            lines: modules.iter().map(|_| OnceCell::new()).collect(),
            bodies: Cache::default(),
            holes: RefCell::default(),
            evaluator: Cell::new(None),
            wanted: Cell::new(None),
            seen: Cell::new(None),
            values: Cache::default(),
            evaluating: RefCell::default(),
            links: RefCell::default(),
            me: OnceCell::new(),
            modules,
            defs: Vec::new(),
            lang: HashMap::default(),
            impls: RefCell::default(),
            written: Default::default(),
            following: Default::default(),
            objects: Default::default(),
            endless: Default::default(),
            problems: RefCell::default(),
            closures: RefCell::default(),
            sending: RefCell::default(),
            varying: OnceCell::new(),
            broken: HashSet::default(),
            generics: Cache::default(),
            preds: Cache::default(),
            sigs: Cache::default(),
            variants: Cache::default(),
            covariance: Cache::default(),
            headers: Cache::default(),
        };
        for m in 0..cx.modules.len() {
            cx.collect(m);
            let tree: &'a Node = cx.modules[m].tree;
            for item in tree.list(f::FILE_ITEMS) {
                for e in std::iter::once(item).chain(item.children()).filter(|n| n.kind == K::Error) {
                    cx.broken.extend(e.text(f::ERROR_RAW).unwrap_or("").split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')));
                }
            }
        }
        for (name, path) in LANG {
            let (module, item) = path.rsplit_once('.').expect("a path");
            if let Some(&d) = cx.paths.get(module).and_then(|&m| cx.names[m].get(item)) {
                cx.lang.insert(name, d);
            }
        }
        cx
    }

    /// The line and the column of an offset in a module, both counted from 1. A column is a character.
    pub fn position(&self, module: usize, offset: u32) -> (u32, u32) {
        let text = self.modules[module].text;
        let starts = self.lines[module].get_or_init(|| std::iter::once(0).chain(text.match_indices('\n').map(|(i, _)| i as u32 + 1)).collect());
        let line = starts.partition_point(|s| *s <= offset);
        let column = text.get(starts[line - 1] as usize..offset as usize).map_or(0, |t| t.chars().count());
        (line as u32, column as u32 + 1)
    }

    fn define(&mut self, kind: DefKind, module: usize, node: &'a Node, parent: Option<DefId>, derived: bool) -> DefId {
        let id = DefId(self.defs.len() as u32);
        let name = if node.kind == K::Impl || node.kind == K::ExternBlock { "" } else { name_of(node) };
        self.defs.push(Def { kind, name, module, node, parent, members: Vec::new(), derived });
        id
    }

    fn collect(&mut self, m: usize) {
        let kind = |n: &Node, in_impl: bool| {
            Some(match n.kind {
                K::Fn => DefKind::Fn,
                K::Struct => DefKind::Struct,
                K::Enum => DefKind::Enum,
                K::Union => DefKind::Union,
                K::Trait => DefKind::Trait,
                K::Impl => DefKind::Impl,
                K::TypeAlias if in_impl => DefKind::AssocType,
                K::TypeAlias => DefKind::Alias,
                K::AssocType => DefKind::AssocType,
                K::Const => DefKind::Const,
                K::Static => DefKind::Static,
                K::ExternBlock => DefKind::Extern,
                _ => return None,
            })
        };
        let derived = self.modules[m].derived.map_or(&[][..], |d| d.list(f::FILE_ITEMS));
        for (n, derived) in self.modules[m].tree.list(f::FILE_ITEMS).iter().map(|n| (n, false)).chain(derived.iter().map(|n| (n, true))) {
            if n.kind == K::Use {
                let path = n.texts(f::USE_PATH).to_vec();
                let name = n.text(f::USE_ALIAS).or(n.texts(f::USE_PATH).last().map(String::as_str)).unwrap_or("");
                self.imports[m].insert(name, path);
                continue;
            }
            let Some(k) = kind(n, false) else { continue };
            let d = self.define(k, m, n, None, derived);
            let members = match n.kind {
                K::Impl => n.list(f::IMPL_MEMBERS),
                K::Trait => n.list(f::TRAIT_MEMBERS),
                K::ExternBlock => n.list(f::EXTERN_BLOCK_MEMBERS),
                _ => &[],
            };
            for x in members {
                if let Some(k) = kind(x, n.kind == K::Impl) {
                    let id = self.define(k, m, x, Some(d), derived);
                    self.defs[d.0 as usize].members.push(id);
                    if n.kind == K::ExternBlock {
                        self.names[m].entry(name_of(x)).or_insert(id);
                    }
                }
            }
            if !self.def(d).name.is_empty() {
                self.names[m].entry(name_of(n)).or_insert(d);
            }
        }
    }

    // ---- problems ----

    pub fn report(&self, module: usize, code: &'static str, at: &Node, message: impl Into<String>, hint: Option<String>) {
        self.report_at(module, code, at.span, message, hint);
    }
    pub fn report_at(&self, module: usize, code: &'static str, at: Span, message: impl Into<String>, hint: Option<String>) {
        let mut d = Diagnostic::error(code, at.start as usize, at.end as usize, message);
        d.hint = hint;
        let same = |p: &Problem| p.module == module && p.diagnostic.start == d.start && p.diagnostic.message == d.message;
        if !self.problems.borrow().iter().any(same) {
            self.problems.borrow_mut().push(Problem { module, diagnostic: d });
        }
    }

    // ---- declarations and names ----

    pub fn def(&self, d: DefId) -> &Def<'a> {
        &self.defs[d.0 as usize]
    }
    pub fn all(&self) -> impl Iterator<Item = DefId> {
        (0..self.defs.len() as u32).map(DefId)
    }
    pub fn lang(&self, name: &str) -> Option<DefId> {
        self.lang.get(name).copied()
    }
    pub fn is_lang(&self, d: DefId, name: &str) -> bool {
        self.lang(name) == Some(d)
    }

    /// Whether something in the program did not parse.
    pub fn is_broken(&self) -> bool {
        !self.broken.is_empty()
    }
    /// Whether a name may be declared by something that did not parse.
    pub fn may_exist(&self, name: &str) -> bool {
        self.broken.contains(name)
    }

    /// The path of a declaration, for messages and symbols.
    pub fn path(&self, d: DefId) -> String {
        let def = self.def(d);
        match def.parent {
            // As in a DeclPath (REP-8).
            Some(p) if self.def(p).kind == DefKind::Impl => {
                let h = self.header(p);
                let owner = if let TyKind::Adt(d, _) = &*self.types.kind(h.self_ty) { self.def(*d).name.to_string() } else { self.show(h.self_ty) };
                let of = h.trait_ref.as_ref().map_or(String::new(), |t| format!("{}.", self.def(t.def).name));
                format!("{}.{owner}.{of}{}", self.modules[def.module].path, def.name)
            }
            Some(p) if self.def(p).kind == DefKind::Trait => format!("{}.{}", self.path(p), def.name),
            _ => format!("{}.{}", self.modules[def.module].path, def.name),
        }
    }

    /// The package of a module: the first part of its path.
    pub fn package_of(&self, module: usize) -> &'a str {
        let path = self.modules[module].path;
        path.split('.').next().unwrap_or(path)
    }

    /// Whether code in `from` may use a declaration (MOD-11).
    pub fn visible(&self, d: DefId, from: usize) -> bool {
        let def = self.def(d);
        let owner = def.parent.filter(|p| matches!(self.def(*p).kind, DefKind::Trait) || self.def(*p).kind == DefKind::Impl && self.header(*p).trait_ref.is_some());
        let d = owner.unwrap_or(d);
        def.module == from || self.def(d).kind == DefKind::Impl || self.sees(self.visibility(d), def.module, from)
    }
    /// The modifier of a declaration: `pub`, `internal` or none.
    pub(crate) fn visibility(&self, d: DefId) -> Option<&str> {
        let n = self.def(d).node;
        n.kind.info().fields.iter().position(|x| x.name == "vis").and_then(|i| n.word(i))
    }
    /// Whether a module can use a field of a type that another one declares.
    pub fn sees_field(&self, x: &Field, owner: usize, from: usize) -> bool {
        self.sees(if x.public { Some("pub") } else { x.internal.then_some("internal") }, owner, from)
    }
    fn sees(&self, vis: Option<&str>, owner: usize, from: usize) -> bool {
        match vis {
            Some("pub") => true,
            Some("internal") => self.package_of(owner) == self.package_of(from) || self.modules[from].library && self.modules[owner].library,
            _ => owner == from,
        }
    }

    pub fn prim(&self, name: &str) -> Option<Ty> {
        Some(match name {
            "bool" => self.types.bool(),
            "char" => self.types.mk(TyKind::Char),
            "str" => self.types.mk(TyKind::Str),
            "f32" => self.types.mk(TyKind::Float(32)),
            "f64" => self.types.mk(TyKind::Float(64)),
            _ => self.types.int(Int::parse(name)?),
        })
    }

    /// Follows a path from a module, in the order of MOD-8. Returns what it finds and how many
    /// segments that took; the rest are members.
    pub fn resolve(&self, module: usize, path: &[&str]) -> Option<(Res, usize)> {
        let found = self.resolve_from(module, path);
        if let Some((res, _)) = &found {
            self.link(module, res);
        }
        found
    }
    /// Notes that a module uses an item of another one.
    pub fn link(&self, module: usize, res: &Res) {
        if let Res::Def(d) = res
            && self.def(*d).module != module && !self.modules[module].library && !self.modules[self.def(*d).module].library
        {
            self.links.borrow_mut().entry((module, self.def(*d).module)).or_default();
        }
    }
    fn resolve_from(&self, module: usize, path: &[&str]) -> Option<(Res, usize)> {
        let first = path[0];
        if let Some(&d) = self.names[module].get(first) {
            return Some((Res::Def(d), 1));
        }
        if let Some(full) = self.imports[module].get(first) {
            let mut all: Vec<&str> = full.iter().map(String::as_str).collect();
            let imported = all.len();
            all.extend(&path[1..]);
            let (res, used) = self.follow(&all, module)?;
            return (used >= imported).then_some((res, used - imported + 1));
        }
        if let Some(t) = self.prim(first) {
            return Some((Res::Prim(t), 1));
        }
        match first {
            "trap" => return Some((Res::Trap, 1)),
            "assert" => return Some((Res::Assert, 1)),
            _ if PRELUDE.contains(&first) => return self.lang(first).map(|d| (Res::Def(d), 1)),
            _ if ALLOCATED.contains(&first) && !(self.modules[module].library && self.modules[module].path.starts_with("core.")) => {
                return self.lang(first).map(|d| (Res::Def(d), 1));
            }
            _ => {}
        }
        self.follow(path, module)
    }

    /// The item with a path that the compiler itself needs.
    pub fn absolute(&self, path: &[&str]) -> Option<(Res, usize)> {
        self.follow(path, 0)
    }
    /// Follows a path that starts at a package, for code in the module `from`.
    pub fn follow(&self, path: &[&str], from: usize) -> Option<(Res, usize)> {
        let (k, m) = (1..=path.len()).rev().find_map(|k| self.paths.get(&path[..k].join(".")).map(|&m| (k, m)))?;
        if self.undeclared(from, m).is_some() {
            return None;
        }
        let Some(item) = path.get(k) else { return Some((Res::Module(m), k)) };
        if let Some(&d) = self.names[m].get(item) {
            return Some((Res::Def(d), k + 1));
        }
        // A re-export (MOD-14).
        let again = self.imports[m].get(item)?;
        let again: Vec<&str> = again.iter().map(String::as_str).collect();
        let public = self.modules[m].tree.list(f::FILE_ITEMS).iter().any(|n| {
            n.kind == K::Use && self.sees(n.word(f::USE_VIS), m, from) && n.text(f::USE_ALIAS).or(n.texts(f::USE_PATH).last().map(String::as_str)) == Some(item)
        });
        let (res, used) = self.follow(&again, m).filter(|_| public)?;
        (used == again.len()).then_some((res, k + 1))
    }

    /// The two packages, if code in one module names another one whose package its manifest does not list (MOD-5).
    fn undeclared(&self, from: usize, to: usize) -> Option<(&'a str, &'a str)> {
        let (own, other) = (self.package_of(from), self.package_of(to));
        if own == other || self.modules[from].library || self.modules[to].library {
            return None;
        }
        let manifest = self.build.packages.get(own)?;
        (!manifest.uses.contains(other)).then_some((own, other))
    }

    /// What the manifest of a package promises about its code: no unsafe code (MOD-3), and which effects its
    /// functions have at most (MOD-20).
    pub fn check_promises(&self, which: &dyn Fn(usize) -> bool) {
        for (m, source) in self.modules.iter().enumerate().filter(|x| which(x.0)) {
            let Some(own) = self.build.packages.get(self.package_of(m)) else { continue };
            let name = self.package_of(m);
            let mut work = vec![source.tree];
            while let Some(n) = work.pop() {
                let what = match n.kind {
                    K::UnsafeBlock => Some("an `unsafe` block"),
                    K::Fn if n.flag(f::FN_UNSAFE) => Some("an unsafe function"),
                    K::Trait if n.flag(f::TRAIT_UNSAFE) => Some("an unsafe trait"),
                    K::Impl if n.text(f::IMPL_UNSAFE_REASON).is_some() => Some("an unsafe implementation"),
                    _ => None,
                };
                if let Some(what) = what.filter(|_| own.safe) {
                    self.report(m, "MOD-3", n, format!("this is {what}, and the manifest of `{name}` says `unsafe = false`"), Some("find a way without it, or write `unsafe = true` there, which everybody who uses the package can see".into()));
                }
                if let Some(allowed) = &own.effects {
                    let has = match n.kind {
                        K::Effects => n.texts(f::EFFECTS_NAMES).iter().map(String::as_str).collect(),
                        K::Fn if n.node(f::FN_EFFECTS).is_none() && n.node(f::FN_BODY).is_some() => vec!["trap"],
                        _ => Vec::new(),
                    };
                    if let Some(e) = has.iter().find(|e| opoka_syntax::tree::EFFECTS.contains(*e) && !allowed.contains(**e)) {
                        let list = allowed.iter().map(String::as_str).collect::<Vec<_>>().join(", ");
                        let hint = if n.kind == K::Fn { "write `effects []` if it cannot trap, or allow the effect there" } else { "allow the effect there, which everybody who uses the package can see, or leave it out" };
                        self.report(m, "MOD-20", n, format!("this has the effect `{e}`, and the manifest of `{name}` allows only [{list}]"), Some(hint.into()));
                    }
                }
                work.extend(n.children());
            }
        }
    }

    /// Whether the trait's methods can be called in a module with `x.m()` (MOD-10).
    pub fn in_scope(&self, t: DefId, module: usize) -> bool {
        self.def(t).module == module
            || PRELUDE.iter().any(|n| self.lang(n) == Some(t))
            || self.imports[module].values().any(|p| {
                let p: Vec<&str> = p.iter().map(String::as_str).collect();
                self.follow(&p, module) == Some((Res::Def(t), p.len()))
            })
    }

    /// Reports an import that leads nowhere, and offers what is called the same elsewhere, such as `core.time.Duration`
    /// for `std.time.Duration`.
    fn wrong_import(&self, m: usize, code: &'static str, n: &Node, path: &[&str], message: String, hint: Option<String>) {
        let name = path[path.len() - 1];
        let ends = |p: &str| p.rsplit('.').next() == Some(name);
        let mut there: Vec<String> = Vec::new();
        for (o, s) in self.modules.iter().enumerate().filter(|x| x.0 != m) {
            if self.names[o].get(name).is_some_and(|&d| self.visible(d, m)) {
                there.push(format!("{}.{name}", s.path));
            }
            if ends(s.path) && s.path.contains('.') {
                there.push(s.path.to_string());
            }
        }
        // Where the name before it is the same too, this is what is meant.
        let near = |p: &String| path.len() > 1 && p.rsplit('.').nth(1) == Some(path[path.len() - 2]);
        if there.iter().any(near) {
            there.retain(near);
        }
        there.sort();
        let sure = there.len() == 1 && (near(&there[0]) || path.len() == 2 && path[0] == "std" || name.starts_with(|c: char| c.is_ascii_uppercase()));
        let written = path.join(".");
        let text = self.modules[m].text.get(n.span.start as usize..n.span.end as usize).unwrap_or("");
        let place = text.find(&written).map(|i| n.span.start as usize + i).filter(|_| there.len() <= 4);
        let hint = match &there[..] {
            [] => hint,
            all if place.is_none() => Some(format!("there is {}", all.iter().take(6).map(|p| format!("`{p}`")).collect::<Vec<_>>().join(", "))),
            _ => None,
        };
        let before = self.problems.borrow().len();
        self.report(m, code, n, message, hint);
        if let (Some(p), Some(start)) = (self.problems.borrow_mut().get_mut(before), place) {
            let fix = |to: String| Fix {
                title: format!("import `{to}`"),
                grade: if sure { Grade::Auto } else { Grade::Review },
                replace: vec![Replacement { start, end: start + written.len(), text: to }],
            };
            p.diagnostic.fixes = there.into_iter().map(fix).collect();
        }
    }

    /// What to write instead of an item that a module does not have: what other libraries call so is something else
    /// here, or a name is nearly right, or the module has only a few.
    pub fn missing_item(&self, path: &[&str], m: usize) -> Option<String> {
        let (name, module) = path.split_last()?;
        let known = match path.join(".").as_str() {
            "std.thread.scope" => "a scope is a value: `var s: Scope = Scope.new();`, then `s.spawn(..)`, and at the end `s.wait();`",
            "std.task.scope" | "std.task.spawn" => "tasks start in a scope: `var s: Scope = await Scope.new();`, then `s.spawn(..)`, and at the end `await s.wait();`",
            "std.task.block_on" => "`task.run(f)` runs a function that can suspend",
            "std.task.spawn_blocking" => "`await task.blocking(f)` runs `f` on a thread, and gives its result",
            "core.mem.drop" => "`let _ = x;` ends `x` here, with all that it holds",
            "core.mem.take" => "`core.mem.replace(&mut place, new)` gives the old value, and `take()` that of an `Option`",
            _ => "",
        };
        if !known.is_empty() {
            return Some(known.into());
        }
        let has = self.items_of(module, m);
        let near = has.iter().map(|x| (opoka_syntax::undefined::distance(name, x), x)).filter(|x| x.0 <= 2 && x.0 < name.len().min(x.1.len())).min();
        match near {
            Some((_, x)) => Some(format!("it has `{x}`")),
            None => (!has.is_empty() && has.len() <= 24).then(|| format!("it has {}", has.join(", "))),
        }
    }

    /// The names of what a module shows to another one.
    fn items_of(&self, module: &[&str], m: usize) -> Vec<&'a str> {
        let Some(&of) = self.paths.get(&module.join(".")) else { return Vec::new() };
        let shown = |x: &&&'a str| self.follow(&module.iter().copied().chain([**x]).collect::<Vec<&str>>(), m).is_some_and(|f| f.1 == module.len() + 1);
        let mut has: Vec<&'a str> = self.names[of].iter().filter(|x| self.visible(*x.1, m)).map(|x| *x.0).chain(self.imports[of].keys().filter(shown).copied()).collect();
        has.sort_unstable();
        has
    }

    fn no_item(&self, m: usize, n: &Node, path: &[&str], of: usize, used: usize) {
        let hint = self.missing_item(&path[..=used], m);
        self.wrong_import(m, "MOD-5", n, path, format!("the module `{}` has no item `{}`", self.modules[of].path, path[used]), hint);
    }

    /// Checks that every import leads somewhere (MOD-5, MOD-11).
    pub fn check_imports(&self, which: &dyn Fn(usize) -> bool) {
        // Every module counts for the links between them, whichever are checked.
        for (m, source) in self.modules.iter().enumerate().filter(|x| !x.1.library) {
            for n in source.tree.list(f::FILE_ITEMS).iter().filter(|n| n.kind == K::Use) {
                let path: Vec<&str> = n.texts(f::USE_PATH).iter().map(String::as_str).collect();
                if let Some((Res::Def(d), _)) = self.follow(&path, m)
                    && self.def(d).module != m
                {
                    self.links.borrow_mut().insert((m, self.def(d).module), Some(n.span));
                }
            }
        }
        for (m, source) in self.modules.iter().enumerate().filter(|x| which(x.0)) {
            for n in source.tree.list(f::FILE_ITEMS).iter().filter(|n| n.kind == K::Use) {
                let path: Vec<&str> = n.texts(f::USE_PATH).iter().map(String::as_str).collect();
                match self.follow(&path, m) {
                    Some((Res::Def(d), used)) if used == path.len() => {
                        let (own, again) = (self.visibility(d), n.word(f::USE_VIS));
                        if !self.visible(d, m) {
                            self.report(m, "MOD-11", n, format!("`{}` is private to its module", path.join(".")), None);
                        } else if again == Some("pub") && own != Some("pub") || again.is_some() && own.is_none() {
                            let has = own.map_or("without a modifier".to_string(), |v| format!("`{v}`"));
                            let (name, again) = (self.def(d).name, again.unwrap_or_default());
                            let hint = if own.is_some() { "write `internal use`, or declare the item `pub`" } else { "remove the modifier, or give the item one" };
                            self.report(m, "MOD-14", n, format!("`{again} use` would show `{name}` to more code than its own declaration, which is {has}"), Some(hint.into()));
                        }
                    }
                    Some((_, used)) if used == path.len() => {}
                    _ if path.iter().any(|x| self.may_exist(x)) => {}
                    Some((Res::Module(o), used)) => self.no_item(m, n, &path, o, used),
                    Some(_) => self.report(m, "MOD-5", n, format!("`{}` is not an item of a module", path.join(".")), None),
                    None if self.paths.values().any(|&o| self.package_of(o) == path[0] && self.undeclared(m, o).is_some()) => {
                        let message = format!("`{}` is in this build, but the manifest of `{}` does not list it as a dependency", path[0], self.package_of(m));
                        self.report(m, "MOD-5", n, message, Some(format!("`opc add {}` with where it comes from writes it there", path[0])));
                    }
                    // A re-export that this module is not meant to see.
                    None if (1..path.len()).any(|k| self.paths.get(&path[..k].join(".")).is_some_and(|&o| self.follow(&path, o).is_some_and(|x| x.1 == path.len()))) => {
                        let message = format!("`{}` is not visible here: that module imports it for itself or for its package only", path.join("."));
                        self.wrong_import(m, "MOD-11", n, &path, message, Some("import it from where it is declared".into()));
                    }
                    None if path[0] == "std" && !self.build.target.hosted() => {
                        let hint = "`core` and `alloc` need none; output goes to whatever the machine has";
                        self.report(m, "MOD-5", n, format!("`std` needs an operating system, and this program is for {}", self.build.target), Some(hint.into()));
                    }
                    None if (1..path.len()).any(|k| self.paths.contains_key(&path[..k].join("."))) => {
                        let used = (1..path.len()).rfind(|k| self.paths.contains_key(&path[..*k].join("."))).expect("there is one");
                        self.no_item(m, n, &path, self.paths[&path[..used].join(".")], used);
                    }
                    None => {
                        let known = self.modules.iter().map(|m| m.path.split('.').next().unwrap_or("")).collect::<std::collections::BTreeSet<_>>();
                        let hint = format!("the packages are {}", known.into_iter().collect::<Vec<_>>().join(", "));
                        self.wrong_import(m, "MOD-5", n, &path, format!("there is no module on the path `{}`", path.join(".")), Some(hint));
                    }
                }
            }
        }
    }

    /// The modules that a module uses.
    pub fn linked(&self, module: &str) -> Vec<String> {
        let Some(&m) = self.paths.get(module) else { return Vec::new() };
        self.links.borrow().range((m, 0usize)..(m + 1, 0usize)).map(|x| self.modules[x.0.1].path.to_string()).collect()
    }
    /// Adds what an earlier run has seen a module use.
    pub fn add_links<'n>(&self, module: &str, used: impl Iterator<Item = &'n str>) {
        let Some(&from) = self.paths.get(module) else { return };
        for to in used.filter_map(|u| self.paths.get(u)) {
            self.links.borrow_mut().entry((from, *to)).or_default();
        }
    }

    /// Modules import each other without cycles (MOD-6). Everything that names anything has been
    /// checked when this is called.
    pub fn check_cycles(&self, which: &dyn Fn(usize) -> bool) {
        let links = self.links.borrow().clone();
        let next = |m: usize| links.range((m, 0usize)..(m + 1, 0usize)).map(|x| x.0.1);
        for (&(from, to), span) in links.iter().filter(|x| which(x.0.0)) {
            // The shortest way back.
            let (mut ways, mut seen) = (VecDeque::new(), HashSet::default());
            ways.push_back(vec![to]);
            seen.insert(to);
            let back = loop {
                let Some(way) = ways.pop_front() else { break None };
                let last = way[way.len() - 1];
                if last == from {
                    break Some(way);
                }
                for m in next(last).filter(|m| seen.insert(*m)) {
                    ways.push_back(way.iter().copied().chain([m]).collect());
                }
            };
            let Some(way) = back else { continue };
            let names: Vec<String> = way.iter().map(|m| format!("`{}`", self.modules[*m].path)).collect();
            let message = format!("`{}` uses {}, and modules do not use each other in a circle", self.modules[from].path, names.join(", which uses "));
            let hint = "put what depends on each other into one module, or what both need into a third";
            self.report_at(from, "MOD-6", span.unwrap_or_default(), message, Some(hint.into()));
        }
    }

    // ---- generics and bounds ----

    fn generic_nodes(&self, d: DefId) -> &'a [Node] {
        let n = self.def(d).node;
        match n.kind {
            K::Fn => n.list(f::FN_GENERICS),
            K::Struct => n.list(f::STRUCT_GENERICS),
            K::Enum => n.list(f::ENUM_GENERICS),
            K::Union => n.list(f::UNION_GENERICS),
            K::Trait => n.list(f::TRAIT_GENERICS),
            K::Impl => n.list(f::IMPL_GENERICS),
            K::TypeAlias => n.list(f::TYPE_ALIAS_GENERICS),
            _ => &[],
        }
    }

    pub fn generics(&self, d: DefId) -> Rc<Generics<'a>> {
        if let Some(g) = self.generics.borrow().get(&d) {
            return g.clone();
        }
        let mut out = Generics::default();
        let block = self.def(d).parent.filter(|p| self.def(*p).kind != DefKind::Extern);
        if let Some(p) = block {
            let g = self.generics(p);
            out.params.extend(g.params.iter().map(|p| GParam { name: p.name.clone(), node: p.node, ..*p }));
        } else if self.def(d).kind == DefKind::Trait {
            out.params.push(GParam { name: "Self".into(), kind: GKind::Type, reference: true, linear: false, node: None });
        }
        out.own = out.params.len();
        let function = self.def(d).kind == DefKind::Fn;
        for n in self.generic_nodes(d).iter().filter(|n| n.kind != K::GenericItem) {
            let (kind, name, reference, linear) = match n.kind {
                K::GenericConst => (GKind::Const, n.text(f::GENERIC_CONST_NAME), false, false),
                K::GenericEffect => (GKind::Effect, n.text(f::GENERIC_EFFECT_NAME), false, false),
                _ => (GKind::Type, n.text(f::GENERIC_TYPE_NAME), n.flag(f::GENERIC_TYPE_REF) || function && takes_callables(n), n.flag(f::GENERIC_TYPE_LINEAR)),
            };
            out.params.push(GParam { name: name.unwrap_or("").into(), kind, reference, linear, node: Some(n) });
        }
        let out = Rc::new(out);
        self.generics.borrow_mut().insert(d, out.clone());
        out
    }

    pub fn scope(&self, d: DefId) -> Scope<'a> {
        let def = self.def(d);
        let block = match def.kind {
            DefKind::Trait | DefKind::Impl => Some(d),
            _ => def.parent.filter(|p| self.def(*p).kind != DefKind::Extern),
        };
        let generics = self.generics(d);
        let self_ty = match (def.kind, block.map(|b| self.def(b).kind)) {
            (DefKind::Struct | DefKind::Enum | DefKind::Union, _) => Some(self.types.mk(TyKind::Adt(d, generics.identity(&self.types)))),
            (_, Some(DefKind::Trait)) => Some(self.types.mk(TyKind::Param(0, "Self".into()))),
            (_, Some(DefKind::Impl)) => {
                let b = block.expect("just matched");
                // The header's own scope has no `Self` yet.
                if def.kind == DefKind::Impl && !self.headers.borrow().contains_key(&b) { None } else { Some(self.header(b).self_ty) }
            }
            _ => None,
        };
        Scope { module: def.module, generics, self_ty, block, owner: d }
    }

    pub fn header(&self, d: DefId) -> Rc<Header> {
        if let Some(h) = self.headers.borrow().get(&d) {
            return h.clone();
        }
        let n = self.def(d).node;
        let sc = Scope { module: self.def(d).module, generics: self.generics(d), self_ty: None, block: None, owner: d };
        let self_ty = n.node(f::IMPL_TARGET).map_or(self.types.error(), |t| self.lower(t, &sc));
        let sc = Scope { self_ty: Some(self_ty), ..sc };
        let trait_ref = n.node(f::IMPL_TRAIT).and_then(|t| self.trait_ref(t, &sc, self_ty));
        let h = Rc::new(Header { trait_ref, self_ty });
        self.headers.borrow_mut().insert(d, h.clone());
        h
    }

    /// A trait written as a path, applied to the type that implements it.
    pub fn trait_ref(&self, path: &Node, sc: &Scope<'a>, self_ty: Ty) -> Option<TraitRef> {
        let segs = path.list(f::TYPE_PATH_SEGMENTS);
        let names: Vec<&str> = segs.iter().map(|s| s.text(f::SEGMENT_NAME).unwrap_or("")).collect();
        match self.resolve(sc.module, &names) {
            Some((Res::Def(d), used)) if used == names.len() && self.def(d).kind == DefKind::Trait => {
                let mut args = vec![Arg::Ty(self_ty)];
                args.extend(self.args(d, segs.last()?.list(f::SEGMENT_ARGS), sc, path, 1)?);
                Some(TraitRef { def: d, args })
            }
            Some(_) => {
                self.report(sc.module, "TYP-34", path, format!("`{}` is not a trait", names.join(".")), None);
                None
            }
            None => {
                self.unresolved(sc.module, path, &names);
                None
            }
        }
    }

    /// A path that leads nowhere. A bare name has been reported by the check for undefined names.
    fn unresolved(&self, module: usize, at: &Node, names: &[&str]) {
        if names.len() > 1 && !names[0].starts_with(|c: char| c.is_ascii_uppercase()) {
            // What is imported stands for its whole path.
            if let Some(path) = self.imports[module].get(names[0]).filter(|p| self.paths.contains_key(&p.join("."))) {
                let whole: Vec<&str> = path.iter().map(String::as_str).chain(names[1..].iter().copied()).collect();
                return self.no_such_item(module, at, &whole, path.len());
            }
            if self.names[module].contains_key(names[0]) || self.imports[module].contains_key(names[0]) {
                return self.report(module, "MOD-8", at, format!("`{}` is no module, and has nothing named `{}` that could stand here", names[0], names[1]), None);
            }
            // A path that starts at a package leads to a module, but not to an item of it.
            let known = !self.names[module].contains_key(names[0]) && !self.imports[module].contains_key(names[0]);
            if let Some(k) = (1..names.len()).rev().find(|k| known && self.paths.contains_key(&names[..*k].join("."))) {
                return self.no_such_item(module, at, names, k);
            }
            return self.nothing_named(module, at.span.start, names);
        }
        // To that check, a variable is a name like any other.
        let around = |n: &&Node| n.span.start <= at.span.start && at.span.end <= n.span.end;
        let item = self.modules[module].tree.list(f::FILE_ITEMS).iter().find(around);
        let mut work: Vec<&Node> = item.into_iter().collect();
        while let Some(n) = work.pop() {
            if matches!(n.kind, K::Param | K::Var | K::PatBind) && n.kind.info().fields.iter().position(|x| x.name == "name").and_then(|i| n.text(i)) == Some(names[0]) {
                return self.report(module, "TYP-2", at, format!("`{}` is a variable, and this has to be a type", names[0]), None);
            }
            work.extend(n.children());
        }
    }

    /// Reports that the module that the first names of a path lead to has no item with the next one.
    fn no_such_item(&self, module: usize, at: &Node, names: &[&str], k: usize) {
        if self.may_exist(names[k]) {
            return;
        }
        let module_name = names[..k].join(".");
        let there: Vec<&str> = opoka_library::for_programs().filter(|m| opoka_library::public(m.1).list(f::FILE_ITEMS).iter().any(|n| {
            let at = n.kind.info().fields.iter().position(|x| x.name == "name");
            n.kind != K::Use && at.and_then(|i| n.text(i)) == Some(names[k])
        })).map(|m| m.0).collect();
        let hint = if there.is_empty() { self.missing_item(&names[..=k], module) } else { Some(format!("it is in {}", there.iter().map(|m| format!("`{m}`")).collect::<Vec<_>>().join(" and in "))) };
        self.report(module, "MOD-8", at, format!("the module `{module_name}` has no item `{}`", names[k]), hint)
    }

    /// Reports the first name of a path at a place, which nothing declares.
    pub fn nothing_named(&self, module: usize, start: u32, names: &[&str]) {
        let s = &self.modules[module];
        let items = s.tree.list(f::FILE_ITEMS);
        // `use screen;` names no module, and that has been reported there.
        if items.iter().any(|n| n.kind == K::Use && n.texts(f::USE_PATH) == [names[0]]) {
            return;
        }
        let item = items.iter().find(|n| n.span.start <= start && start < n.span.end).unwrap_or(s.tree);
        // The only module of the library with this name that has what the path asks for, if there is one.
        let has = |text: &str| opoka_library::public(text).list(f::FILE_ITEMS).iter().any(|n| {
            let at = n.kind.info().fields.iter().position(|x| x.name == "name");
            n.kind != K::Use && at.and_then(|i| n.text(i)) == Some(names[1])
        });
        let ending = format!(".{}", names[0]);
        let own = (0..self.modules.len()).find(|&m| self.modules[m].path.ends_with(&ending) && self.names[m].contains_key(names[1]) && self.undeclared(module, m).is_none()).map(|m| self.modules[m].path);
        let mut there = opoka_library::for_programs().filter(|m| m.0.rsplit('.').next() == Some(names[0]) && has(m.1)).map(|m| m.0);
        let sure = there.next().filter(|_| there.next().is_none());
        let sure = own.or(sure);
        let d = opoka_syntax::undefined::unknown(s.text, s.tree, item, names[0], start as usize, sure);
        let same = |p: &Problem| p.module == module && p.diagnostic.start == d.start && p.diagnostic.message == d.message;
        if !self.problems.borrow().iter().any(same) {
            self.problems.borrow_mut().push(Problem { module, diagnostic: d });
        }
    }

    /// What the bounds say, those of the enclosing impl or trait included.
    pub fn preds(&self, d: DefId) -> Rc<Vec<Pred>> {
        if let Some(p) = self.preds.borrow().get(&d) {
            return p.clone();
        }
        let def = self.def(d);
        let mut out = Vec::new();
        if let Some(p) = def.parent.filter(|p| self.def(*p).kind != DefKind::Extern) {
            out.extend(self.preds(p).iter().cloned());
        }
        let sc = self.scope(d);
        let g = sc.generics.clone();
        out.extend((g.own.min(g.params.len())..g.params.len()).filter(|i| g.params[*i].reference).map(|i| Pred::Ref(i as u32)));
        if def.kind == DefKind::Trait {
            out.push(Pred::Ref(0));
            let me = sc.self_ty.expect("a trait has Self");
            out.push(Pred::Trait(TraitRef { def: d, args: g.identity(&self.types) }));
            for b in def.node.list(f::TRAIT_SUPERTRAITS) {
                self.bound(b, me, &sc, &mut out);
            }
        }
        for (i, p) in g.params.iter().enumerate().skip(g.own) {
            if let (GKind::Type, Some(n)) = (p.kind, p.node) {
                let t = self.types.mk(TyKind::Param(i as u32, p.name.clone()));
                for b in n.list(f::GENERIC_TYPE_BOUNDS) {
                    self.bound(b, t, &sc, &mut out);
                }
            }
        }
        for n in self.generic_nodes(d).iter().filter(|n| n.kind == K::GenericItem) {
            let (base, name) = (n.text(f::GENERIC_ITEM_BASE).unwrap_or(""), n.text(f::GENERIC_ITEM_NAME).unwrap_or(""));
            let Some(i) = g.params.iter().position(|p| *p.name == *base && p.kind == GKind::Type) else {
                self.report(sc.module, "TYP-53", n, format!("`{base}` is no type parameter here"), None);
                continue;
            };
            let t = self.projection(self.types.mk(TyKind::Param(i as u32, base.into())), name, &sc, n);
            for b in n.list(f::GENERIC_ITEM_BOUNDS) {
                self.bound(b, t, &sc, &mut out);
            }
            if let (Some(v), TyKind::Proj(r, name)) = (n.node(f::GENERIC_ITEM_VALUE), &*self.types.kind(t)) {
                let v = self.lower(v, &sc);
                // Nothing is said twice, and nothing in a circle.
                let said = |k: &TyKind| matches!(k, TyKind::Proj(x, m) if (x, m) == (r, name) || out.iter().any(|p| matches!(p, Pred::Equal(y, o, _) if (x, m) == (y, o))));
                let names = |p: &Pred| matches!(p, Pred::Equal(_, _, x) if self.types.any(*x, &mut |k| matches!(k, TyKind::Proj(x, m) if (x, m) == (r, name))));
                if said(&self.types.kind(t)) && out.iter().any(|p| matches!(p, Pred::Equal(y, o, _) if (r, name) == (y, o))) || self.types.any(v, &mut |k| said(k)) || out.iter().any(names) {
                    self.report(sc.module, "TYP-53", n, format!("another bound says already what `{base}.{name}` is, or refers to it"), Some("let all be the same parameter: `[I: Iterator, J: Iterator, T, I.Item = T, J.Item = T]`".into()));
                    continue;
                }
                out.push(Pred::Equal(r.clone(), name.clone(), v));
            }
        }
        // A bound also says what its supertraits say.
        let mut i = 0;
        while i < out.len() {
            if let Pred::Trait(t) = out[i].clone() {
                for s in self.supertraits(&t) {
                    let p = Pred::Trait(s);
                    if !out.contains(&p) {
                        out.push(p);
                    }
                }
            }
            i += 1;
        }
        let out = Rc::new(out);
        self.preds.borrow_mut().insert(d, out.clone());
        out
    }

    pub fn supertraits(&self, t: &TraitRef) -> Vec<TraitRef> {
        let def = self.def(t.def);
        let g = self.generics(t.def);
        let sc = Scope { module: def.module, generics: g, self_ty: Some(self.types.mk(TyKind::Param(0, "Self".into()))), block: Some(t.def), owner: t.def };
        let me = sc.self_ty.expect("just set");
        let mut out = Vec::new();
        for b in def.node.list(f::TRAIT_SUPERTRAITS) {
            self.bound(b, me, &sc, &mut out);
        }
        out.into_iter().filter_map(|p| if let Pred::Trait(s) = p { Some(self.types.subst_trait(&s, &t.args)) } else { None }).collect()
    }

    fn bound(&self, b: &Node, t: Ty, sc: &Scope<'a>, out: &mut Vec<Pred>) {
        let Some(path) = b.node(f::BOUND_PATH) else { return };
        if let Some(sig) = b.node(f::BOUND_SIG) {
            let kind = match path.list(f::TYPE_PATH_SEGMENTS).last().and_then(|s| s.text(f::SEGMENT_NAME)) {
                Some("Fn") => CallKind::Fn,
                Some("FnMut") => CallKind::FnMut,
                Some("FnOnce") => CallKind::FnOnce,
                _ => return self.report(sc.module, "TYP-40", b, "only `Fn`, `FnMut` and `FnOnce` take a call signature", None),
            };
            let ty = FnTy {
                params: sig.list(f::BOUND_SIG_PARAMS).iter().map(|p| self.lower(p, sc)).collect(),
                fails: sig.node(f::BOUND_SIG_FAILS).map(|t| self.lower(t, sc)),
                effects: self.effects(sig.node(f::BOUND_SIG_EFFECTS), sc),
                ret: sig.node(f::BOUND_SIG_RET).map_or(self.types.unit(), |t| self.lower(t, sc)),
                c: false,
            };
            out.push(Pred::Call(t, kind, ty));
        } else if let Some(r) = self.trait_ref(path, sc, t) {
            out.push(Pred::Trait(r));
        }
    }

    /// An `effects` clause; without one, the default is `[trap]` (EFF-3).
    pub fn effects(&self, n: Option<&Node>, sc: &Scope<'a>) -> Effects {
        let Some(n) = n else { return Effects::of(TRAP) };
        let mut out = Effects::default();
        for name in n.texts(f::EFFECTS_NAMES) {
            if let Some(i) = EFFECTS.iter().position(|e| e == name) {
                out.known |= [ALLOC, BLOCK, IO, SUSPEND, TRAP][i];
            } else if let Some(i) = sc.generics.params.iter().position(|p| *p.name == **name && p.kind == GKind::Effect) {
                out.add(&Effects { params: vec![(i as u32, name.as_str().into())], ..Effects::default() });
            } else if let Some(i) = sc.generics.params.iter().position(|p| *p.name == **name && p.kind == GKind::Type) {
                out.add(&Effects { of: vec![(self.types.mk(TyKind::Param(i as u32, name.as_str().into())), name.as_str().into())], ..Effects::default() });
            } else if let (Some(t), "Self") = (sc.self_ty, name.as_str()) {
                out.add(&Effects { of: vec![(t, name.as_str().into())], ..Effects::default() });
            }
        }
        out
    }

    // ---- types ----

    /// The type that a node writes.
    pub fn lower(&self, n: &Node, sc: &Scope<'a>) -> Ty {
        let t = self.lower_any(n, sc);
        if matches!(&*self.types.kind(t), TyKind::Dyn(_)) {
            self.no_size(sc.module, n, t, "this would hold");
            return self.types.error();
        }
        t
    }
    /// A value whose type is known only at run time has to be behind something (TYP-41).
    pub fn no_size(&self, module: usize, at: &Node, t: Ty, what: &str) {
        let name = self.show(t);
        let message = format!("{what} a `{name}` itself, and its size is known only when the program runs");
        self.report(module, "TYP-41", at, message, Some(format!("`&{name}` borrows one, and a `Box[{name}]` owns one")));
    }
    /// Whether a declaration can stand between a `dyn` and what holds it.
    pub fn points(&self, d: DefId) -> bool {
        ["Box", "Ptr", "PtrMut"].iter().any(|x| self.is_lang(d, x))
    }

    /// Lowers a type that is behind a borrow or a pointer, or an alias, where `dyn` may stand.
    pub fn lower_any(&self, n: &Node, sc: &Scope<'a>) -> Ty {
        let t = &self.types;
        let inner = |field: usize| n.node(field).map_or(t.error(), |x| self.lower(x, sc));
        match n.kind {
            K::TypePath => self.lower_path(n, sc),
            K::TypeRef => {
                let e = n.node(f::TYPE_REF_INNER).map_or(t.error(), |x| self.lower_any(x, sc));
                if let (TyKind::Fn(sig), false, Some(K::TypeFn)) = (&*t.kind(e), n.flag(f::TYPE_REF_MUT), n.node(f::TYPE_REF_INNER).map(|i| i.kind)) {
                    return t.mk(TyKind::Callable(sig.clone()));
                }
                t.mk(if n.flag(f::TYPE_REF_MUT) { TyKind::RefMut(e) } else { TyKind::Ref(e) })
            }
            K::TypeStatic => {
                let e = inner(f::TYPE_STATIC_INNER);
                if !t.has_error(e) && !self.is_ref(e, &sc.generics) {
                    self.report(sc.module, "TYP-29", n, format!("`{}` borrows nothing, so it is never `static`", self.show(e)), Some("remove `static`".into()));
                    return e;
                }
                t.mk(TyKind::Static(e))
            }
            K::TypeTuple => t.mk(TyKind::Tuple(n.list(f::TYPE_TUPLE_ELEMS).iter().map(|x| self.lower(x, sc)).collect())),
            K::TypeArray => {
                let len = n.node(f::TYPE_ARRAY_LEN).map_or(Const::Error, |l| self.length(l, sc));
                t.mk(TyKind::Array(inner(f::TYPE_ARRAY_ELEM), len))
            }
            K::TypeNever => t.never(),
            K::TypeArgInt | K::TypeArgExpr => {
                self.report(sc.module, "TYP-47", n, "this parameter stands for a type, and this is a number", None);
                t.error()
            }
            K::TypeFn => t.mk(TyKind::Fn(Box::new(FnTy {
                params: n.list(f::TYPE_FN_PARAMS).iter().map(|x| self.lower(x, sc)).collect(),
                fails: n.node(f::TYPE_FN_FAILS).map(|x| self.lower(x, sc)),
                effects: self.effects(n.node(f::TYPE_FN_EFFECTS), sc),
                ret: n.node(f::TYPE_FN_RET).map_or(t.unit(), |x| self.lower(x, sc)),
                c: false,
            }))),
            K::TypeExternFn => t.mk(TyKind::Fn(Box::new(FnTy {
                params: n.list(f::TYPE_EXTERN_FN_PARAMS).iter().map(|x| self.lower(x, sc)).collect(),
                fails: None,
                effects: self.effects(n.node(f::TYPE_EXTERN_FN_EFFECTS), sc),
                ret: n.node(f::TYPE_EXTERN_FN_RET).map_or(t.unit(), |x| self.lower(x, sc)),
                c: true,
            }))),
            K::TypeDyn => {
                let all: Vec<TraitRef> = n.list(f::TYPE_DYN_BOUNDS).iter().filter_map(|b| b.node(f::BOUND_PATH)).filter_map(|p| self.trait_ref(p, sc, t.unit())).collect();
                let has = |name: &str| all.iter().any(|r| self.is_lang(r.def, name));
                let marks = t.marks(has("Send"), has("Sync"));
                match all.into_iter().find(|r| !self.is_lang(r.def, "Send") && !self.is_lang(r.def, "Sync")) {
                    Some(mut r) => {
                        r.args[0] = Arg::Ty(marks);
                        if ["Fn", "FnMut", "FnOnce"].iter().any(|f| self.is_lang(r.def, f)) {
                            let hint = "`&fn(u32) -> u32` borrows a closure; to keep one, write a trait with a method `call`, implement it for a struct that holds the closure, as in `struct Task[F] { run: F }`, and keep a `Box` of that trait";
                            self.report(sc.module, "TYP-41", n, format!("`{}` cannot be used as `dyn`", self.def(r.def).name), Some(hint.into()));
                            return t.error();
                        }
                        if let Some(why) = self.not_an_object(r.def) {
                            self.report(sc.module, "TYP-41", n, format!("`{}` cannot be used as `dyn`: {why}", self.def(r.def).name), None);
                            return t.error();
                        }
                        t.mk(TyKind::Dyn(r))
                    }
                    None => t.error(),
                }
            }
            _ => t.error(),
        }
    }

    fn lower_path(&self, n: &Node, sc: &Scope<'a>) -> Ty {
        let segs = n.list(f::TYPE_PATH_SEGMENTS);
        let names: Vec<&str> = segs.iter().map(|s| s.text(f::SEGMENT_NAME).unwrap_or("")).collect();
        let first = names[0];
        let param = sc.generics.params.iter().position(|p| *p.name == *first && p.kind == GKind::Type);
        // Only a declared type has parameters.
        let bare = |t: Ty| {
            if !segs[0].list(f::SEGMENT_ARGS).is_empty() {
                self.report(sc.module, "TYP-47", n, format!("`{first}` takes no arguments"), None);
            }
            t
        };
        if first == "Self" || param.is_some() {
            bare(self.types.error());
            let base = match (param, sc.self_ty) {
                (Some(i), _) => self.types.mk(TyKind::Param(i as u32, first.into())),
                (None, Some(t)) => t,
                (None, None) => return self.types.error(),
            };
            return match names.get(1) {
                None => base,
                Some(item) => self.projection(base, item, sc, n),
            };
        }
        match self.resolve(sc.module, &names) {
            Some((Res::Prim(t), 1)) if names.len() == 1 => bare(t),
            Some((Res::Def(d), used)) if used == names.len() => {
                if !self.visible(d, sc.module) {
                    self.report(sc.module, "MOD-11", n, format!("`{}` is private to its module", names.join(".")), None);
                }
                self.lower_def(d, segs[used - 1].list(f::SEGMENT_ARGS), sc, n)
            }
            Some(_) => {
                self.report(sc.module, "TYP-2", n, format!("`{}` is not a type", names.join(".")), None);
                self.types.error()
            }
            None => {
                self.unresolved(sc.module, n, &names);
                self.types.error()
            }
        }
    }

    /// A declared type with the arguments that are written.
    pub fn lower_def(&self, d: DefId, args: &[Node], sc: &Scope<'a>, at: &Node) -> Ty {
        let kind = self.def(d).kind;
        if !matches!(kind, DefKind::Struct | DefKind::Enum | DefKind::Union | DefKind::Alias) {
            self.report(sc.module, "TYP-2", at, format!("`{}` is not a type", self.def(d).name), None);
            return self.types.error();
        }
        let Some(args) = self.args(d, args, sc, at, 0) else { return self.types.error() };
        if kind == DefKind::Alias {
            let value = self.def(d).node.node(f::TYPE_ALIAS_VALUE).map(|v| self.stands_for(d, || self.lower_any(v, &self.scope(d))));
            return match value {
                Some(Some(t)) => self.types.subst(t, &args),
                Some(None) => {
                    let hint = "a struct or an enum can hold itself, behind a `Box`";
                    self.report(sc.module, "TYP-2", at, format!("`{}` stands for itself here, so it is no type", self.def(d).name), Some(hint.into()));
                    self.types.error()
                }
                None => self.types.error(),
            };
        }
        self.adt(d, args)
    }

    /// Follows a name to what it stands for, unless that is going on already.
    fn stands_for<T>(&self, d: DefId, look: impl FnOnce() -> T) -> Option<T> {
        if self.following.borrow().contains(&d) {
            return None;
        }
        self.following.borrow_mut().push(d);
        let found = look();
        self.following.borrow_mut().pop();
        Some(found)
    }

    /// A declared type with its arguments. Some of the library's declarations stand for types that
    /// the language has built in.
    pub fn adt(&self, d: DefId, args: Vec<Arg>) -> Ty {
        let one = || args.first().and_then(Arg::ty).unwrap_or(self.types.error());
        let kind = match self.lang.iter().find(|x| *x.1 == d).map(|x| *x.0) {
            Some("Span") => TyKind::Span(one()),
            Some("SpanMut") => TyKind::SpanMut(one()),
            Some("Ptr") => TyKind::Ptr(one()),
            Some("PtrMut") => TyKind::PtrMut(one()),
            _ => TyKind::Adt(d, args),
        };
        self.types.mk(kind)
    }

    /// The arguments for the parameters of `d` from `skip` on. Missing ones take their defaults.
    fn args(&self, d: DefId, nodes: &[Node], sc: &Scope<'a>, at: &Node, skip: usize) -> Option<Vec<Arg>> {
        let g = self.generics(d);
        let mut out: Vec<Arg> = Vec::new();
        for (i, p) in g.params.iter().enumerate().skip(skip) {
            let arg = match (nodes.get(i - skip), p.node.and_then(|n| if n.kind == K::GenericType { n.node(f::GENERIC_TYPE_DEFAULT) } else { None })) {
                (Some(n), _) => {
                    let a = self.arg(n, p.kind, sc);
                    if let Arg::Ty(t) = a {
                        self.check_kind_of_arg(d, p, t, sc, n);
                    }
                    a
                }
                (None, Some(default)) => {
                    // It may speak of the parameters before it.
                    let before: Vec<Arg> = std::iter::repeat_n(Arg::Ty(self.types.error()), skip).chain(out.iter().cloned()).collect();
                    Arg::Ty(self.types.subst(self.lower(default, &self.scope(d)), &before))
                }
                (None, None) => {
                    let (want, name) = (g.params.len() - skip, self.def(d).name);
                    let shown: Vec<&str> = g.params.iter().skip(skip).map(|p| &*p.name).collect();
                    self.report(sc.module, "TYP-47", at, format!("`{name}` takes {want} argument{}: `{name}[{}]`", if want == 1 { "" } else { "s" }, shown.join(", ")), None);
                    return None;
                }
            };
            out.push(arg);
        }
        if nodes.len() > g.params.len() - skip {
            self.report(sc.module, "TYP-47", at, format!("`{}` takes {} arguments, not {}", self.def(d).name, g.params.len() - skip, nodes.len()), None);
            return None;
        }
        if !nodes.is_empty() {
            let args = std::iter::repeat_n(Arg::Ty(self.types.error()), skip).chain(out.iter().cloned()).collect();
            self.written.borrow_mut().push(Written { module: sc.module, at: at.span, owner: sc.owner, of: d, args });
        }
        Some(out)
    }

    /// Holds what is written behind the names of types and traits against their bounds (TYP-36).
    pub fn check_written(&self, which: &dyn Fn(usize) -> bool) {
        let written = std::mem::take(&mut *self.written.borrow_mut());
        for w in written.into_iter().filter(|w| which(w.module)) {
            // A call may have said it already.
            if self.problems.borrow().iter().any(|p| p.module == w.module && p.diagnostic.code == "TYP-36" && p.diagnostic.start == w.at.start as usize) {
                continue;
            }
            let env = self.preds(w.owner);
            for p in self.preds(w.of).iter() {
                let Pred::Trait(r) = p else { continue };
                let r = self.types.subst_trait(r, &w.args);
                if !r.args.iter().any(|a| a.ty().is_some_and(|t| self.types.has_error(t))) && self.prove(&r, &env).is_none() {
                    let (name, of) = (self.def(r.def).name, self.def(w.of).name);
                    let hint = if let TyKind::Param(_, p) = &*self.types.kind(r.self_ty()) { Some(format!("add the bound: `{p}: {name}`")) } else { None };
                    self.report_at(w.module, "TYP-36", w.at, format!("`{}` does not implement `{name}`, which `{of}` needs", self.show(r.self_ty())), hint);
                    break;
                }
            }
        }
    }

    /// A parameter takes ref types and linear types only if it says so (TYP-30).
    fn check_kind_of_arg(&self, d: DefId, p: &GParam, t: Ty, sc: &Scope<'a>, at: &Node) {
        if !p.reference && self.is_ref(t, &sc.generics) {
            let shown = self.show(t);
            let callable = matches!(&*self.types.kind(t), TyKind::Param(i, _) if sc.generics.params.get(*i as usize).and_then(|p| p.node).is_some_and(takes_callables));
            if !callable {
                let message = format!("`{}` of `{}` takes no borrows or views, and `{shown}` is one", p.name, self.def(d).name);
                self.report(sc.module, "TYP-30", at, message, Some(match &*self.types.kind(t) {
                    TyKind::Str => "a `String` owns its text, and `String.from(text)` makes one".into(),
                    TyKind::Span(_) => "a `Vec` owns its elements".into(),
                    _ => "own the data, or use a `static` type".to_string(),
                }));
                return;
            }
            let before = self.problems.borrow().len();
            let message = format!("`{}` of `{}` takes no borrows, and a callable of type `{shown}` may hold some", p.name, self.def(d).name);
            self.report(sc.module, "TYP-30", at, message, Some("a callable that is kept must not borrow".into()));
            if let Some(p) = self.problems.borrow_mut().get_mut(before) {
                let start = at.span.start as usize;
                p.diagnostic.fixes = vec![Fix { title: format!("write `static {shown}`"), grade: Grade::Review, replace: vec![Replacement { start, end: start, text: "static ".into() }] }];
            }
        } else if !p.linear && self.is_linear(t, &sc.generics) {
            self.report(sc.module, "TYP-30", at, format!("`{}` of `{}` takes no linear types, and `{}` is one", p.name, self.def(d).name, self.show(t)), None);
        } else if matches!(&*self.types.kind(t), TyKind::Dyn(_)) && !self.points(d) {
            self.no_size(sc.module, at, t, &format!("`{}` would hold", self.def(d).name));
        } else if let Some((code, why)) = self.unfit(sc.module, d, t) {
            self.report(sc.module, code, at, why, None);
        }
    }

    /// Why `Atomic` or `Volatile` cannot hold a type (TYP-25, HW-1). The library itself is free to
    /// speak of any type.
    pub fn unfit(&self, module: usize, d: DefId, t: Ty) -> Option<(&'static str, String)> {
        use TyKind as T;
        let atomic = self.is_lang(d, "Atomic");
        if !atomic && !self.is_lang(d, "Volatile") || self.modules[module].library {
            return None;
        }
        let shown = self.show(t);
        let size = match &*self.types.kind(self.types.plain(t)) {
            T::Error => return None,
            T::Param(..) | T::Proj(..) => {
                let (code, what) = if atomic { ("TYP-25", "`Atomic` holds an integer, a `bool` or a raw pointer") } else { ("HW-1", "`Volatile` holds an integer or a struct with a bit layout") };
                return Some((code, format!("{what}, and `{shown}` can be any type")));
            }
            T::Int(i) => i.size(),
            T::Bool | T::Ptr(_) | T::PtrMut(_) if atomic => 8,
            T::Adt(d, _) if !atomic => match self.layout(*d) {
                Some(Layout::Bits(i)) => i.size(),
                _ => 0,
            },
            _ => 0,
        };
        match (size, atomic) {
            (0, true) => Some(("TYP-25", format!("`Atomic` holds an integer, a `bool` or a raw pointer, and `{shown}` is none of them"))),
            (0, false) => Some(("HW-1", format!("`Volatile` holds an integer or a struct with a bit layout, and `{shown}` is neither"))),
            (9.., true) => Some((UNSUPPORTED, format!("this compiler has no atomic operations of {size} bytes, which `{shown}` would need"))),
            (9.., false) => Some(("HW-1", format!("a volatile access has 1, 2, 4 or 8 bytes, and `{shown}` has {size}"))),
            _ => None,
        }
    }

    /// Why a trait cannot be used as `dyn` (TYP-41). A method can take an object of its own trait, and that is looked at
    /// only once.
    fn not_an_object(&self, t: DefId) -> Option<String> {
        if self.objects.borrow().contains(&t) {
            return None;
        }
        self.objects.borrow_mut().push(t);
        let why = self.why_not_an_object(t);
        self.objects.borrow_mut().pop();
        why
    }
    fn why_not_an_object(&self, t: DefId) -> Option<String> {
        for &m in &self.def(t).members {
            let def = self.def(m);
            if def.kind != DefKind::Fn {
                return Some(format!("it declares `{}`, which differs from type to type", def.name));
            }
            if self.generics(m).params.len() > self.generics(m).own {
                return Some(format!("`{}` has generic parameters", def.name));
            }
            let sig = self.sig(m);
            if sig.receiver.is_none() {
                return Some(format!("`{}` has no receiver", def.name));
            }
            let mentions = |t: Ty| self.types.any(t, &mut |k| matches!(k, TyKind::Param(0, _)));
            if sig.ty.params[1..].iter().any(|t| mentions(*t)) || mentions(sig.ty.ret) {
                return Some(format!("`{}` mentions `Self`", def.name));
            }
            if sig.receiver == Some(Receiver::Value) {
                return Some(format!("`{}` takes `self` by value, whose size is not known", def.name));
            }
            if !sig.ty.effects.of.is_empty() {
                return Some(format!("what `{}` does differs from type to type", def.name));
            }
            if sig.ty.effects.known & SUSPEND != 0 {
                return Some(format!("`{}` can suspend, and whoever waits for it has to know how much memory it needs", def.name));
            }
        }
        None
    }

    /// One argument, for a parameter of the given kind.
    pub fn arg(&self, n: &Node, kind: GKind, sc: &Scope<'a>) -> Arg {
        match kind {
            GKind::Type => Arg::Ty(self.lower_any(n, sc)),
            GKind::Const => Arg::Const(match n.kind {
                K::TypeArgInt => parse_u64(n.text(f::TYPE_ARG_INT_VALUE).unwrap_or("")).map_or(Const::Error, Const::Value),
                K::TypeArgExpr => n.node(f::TYPE_ARG_EXPR_EXPR).map_or(Const::Error, |e| self.const_expr(e, sc)),
                K::TypePath => {
                    let segs = n.list(f::TYPE_PATH_SEGMENTS);
                    let names: Vec<&str> = segs.iter().map(|s| s.text(f::SEGMENT_NAME).unwrap_or("")).collect();
                    self.const_path(&names, sc, n)
                }
                _ => {
                    self.report(sc.module, "TYP-47", n, "this parameter stands for a number, and this is a type", None);
                    Const::Error
                }
            }),
            GKind::Effect => {
                let name = if n.kind == K::TypePath { n.list(f::TYPE_PATH_SEGMENTS).last().and_then(|s| s.text(f::SEGMENT_NAME)) } else { None };
                let p = sc.generics.params.iter().position(|p| Some(&*p.name) == name && p.kind == GKind::Effect);
                Arg::Effects(match (p, name) {
                    (Some(i), Some(name)) => Effects { params: vec![(i as u32, name.into())], ..Effects::default() },
                    _ => {
                        let hint = "effects are learned from the functions that a call is given; a function with a parameter `effect E` can write `E` here";
                        self.report(sc.module, "EFF-8", n, "an effect parameter stands here, and nothing else can", Some(hint.into()));
                        Effects::default()
                    }
                })
            }
        }
    }

    fn length(&self, n: &Node, sc: &Scope<'a>) -> Const {
        match n.kind {
            K::LenInt => parse_u64(n.text(f::LEN_INT_VALUE).unwrap_or("")).map_or(Const::Error, Const::Value),
            K::LenPath => {
                let names: Vec<&str> = n.texts(f::LEN_PATH_PATH).iter().map(String::as_str).collect();
                self.const_path(&names, sc, n)
            }
            _ => n.node(f::LEN_EXPR_EXPR).map_or(Const::Error, |e| self.const_expr(e, sc)),
        }
    }

    fn const_path(&self, names: &[&str], sc: &Scope<'a>, at: &Node) -> Const {
        if let [one] = names
            && let Some(i) = sc.generics.params.iter().position(|p| *p.name == **one && p.kind == GKind::Const) {
                return Const::Param(i as u32, (*one).into());
            }
        match self.resolve(sc.module, names) {
            Some((Res::Def(d), used)) if used == names.len() && self.def(d).kind == DefKind::Const => {
                let Some(v) = self.def(d).node.node(f::CONST_VALUE) else { return Const::Error };
                if !is_simple(v) {
                    return self.calculated(d, sc, at);
                }
                self.stands_for(d, || self.const_expr(v, &self.scope(d))).unwrap_or_else(|| {
                    self.report(sc.module, "CMP-2", at, format!("the value of `{}` depends on itself", self.def(d).name), None);
                    Const::Error
                })
            }
            Some(_) => {
                self.report(sc.module, "SYN-45", at, format!("`{}` is not a constant", names.join(".")), None);
                Const::Error
            }
            None => {
                self.unresolved(sc.module, at, names);
                Const::Error
            }
        }
    }

    /// The value of a constant that a type needs, from the evaluator (CMP-1).
    fn calculated(&self, d: DefId, sc: &Scope<'a>, at: &Node) -> Const {
        let name = self.def(d).name;
        let (Some(evaluator), Some(cx)) = (self.evaluator.get(), self.me.get().and_then(Weak::upgrade)) else {
            self.report(sc.module, UNSUPPORTED, at, format!("`{name}` cannot be calculated here"), None);
            return Const::Error;
        };
        if let Some(v) = self.values.borrow().get(&d) {
            let round = self.evaluating.borrow().iter().position(|x| *x == d);
            if let Some(i) = round {
                self.evaluating.borrow_mut().remove(i);
                self.report(sc.module, "CMP-2", at, format!("the value of `{name}` depends on itself"), None);
            }
            return v.clone();
        }
        self.values.borrow_mut().insert(d, Const::Error);
        self.evaluating.borrow_mut().push(d);
        let before = self.problems.borrow().len();
        let value = match evaluator(&Program { cx }, d) {
            Ok(v) => Const::Value(v),
            Err(why) => {
                // If something that it needs is wrong, that has been said.
                if self.problems.borrow().len() == before {
                    self.report(sc.module, "CMP-2", at, format!("`{name}` has no value: {why}"), None);
                }
                Const::Error
            }
        };
        self.evaluating.borrow_mut().retain(|x| *x != d);
        self.values.borrow_mut().insert(d, value.clone());
        value
    }
    /// Whether something in a declaration has been reported. A constant that needs it is not calculated.
    pub fn is_troubled(&self, d: DefId) -> bool {
        let def = self.def(d);
        let inside = def.node.span.start as usize..def.node.span.end as usize;
        self.problems.borrow().iter().any(|p| p.module == def.module && inside.contains(&p.diagnostic.start))
    }
    /// Whether a type needed the value of a constant, and it has none.
    pub fn has_no_value(&self, d: DefId) -> bool {
        matches!(self.values.borrow().get(&d), Some(Const::Error))
    }

    /// The value of a simple constant expression in a type.
    /// The number that a constant is, if it is written with literals, other such constants and arithmetic. What has no value is
    /// reported where it stands, not here.
    pub fn number(&self, d: DefId) -> Option<u64> {
        self.number_of(self.def(d).node.node(f::CONST_VALUE)?, self.def(d).module, 0)
    }
    fn number_of(&self, n: &Node, module: usize, depth: u32) -> Option<u64> {
        match n.kind {
            K::LitInt => parse_u64(n.text(f::LIT_INT_VALUE)?),
            K::Name | K::Dot if depth < 32 => {
                let names = names_of(n)?;
                match self.resolve(module, &names) {
                    Some((Res::Def(d), used)) if used == names.len() && self.def(d).kind == DefKind::Const => self.number_of(self.def(d).node.node(f::CONST_VALUE)?, self.def(d).module, depth + 1),
                    _ => None,
                }
            }
            K::Binary => {
                let a = self.number_of(n.node(f::BINARY_LHS)?, module, depth)?;
                let b = self.number_of(n.node(f::BINARY_RHS)?, module, depth)?;
                match n.word(f::BINARY_OP)? {
                    "add" => a.checked_add(b),
                    "sub" => a.checked_sub(b),
                    "mul" => a.checked_mul(b),
                    "div" => a.checked_div(b),
                    "rem" => a.checked_rem(b),
                    "shl" => a.checked_shl(u32::try_from(b).ok()?),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    pub fn const_expr(&self, n: &Node, sc: &Scope<'a>) -> Const {
        let value = |c: Const| if let Const::Value(v) = c { Some(v) } else { None };
        match n.kind {
            K::LitInt => parse_u64(n.text(f::LIT_INT_VALUE).unwrap_or("")).map_or(Const::Error, Const::Value),
            K::Name => self.const_path(&[n.text(f::NAME_NAME).unwrap_or("")], sc, n),
            K::Dot if let Some(names) = names_of(n) => self.const_path(&names, sc, n),
            K::Binary => {
                let side = |field| n.node(field).map_or(Const::Error, |x| self.const_expr(x, sc));
                let (a, b) = (side(f::BINARY_LHS), side(f::BINARY_RHS));
                if a == Const::Error || b == Const::Error {
                    return Const::Error; // which has been said
                }
                let (Some(a), Some(b)) = (value(a), value(b)) else {
                    self.report(sc.module, UNSUPPORTED, n, "this compiler cannot calculate with constant parameters in types yet", None);
                    return Const::Error;
                };
                let r = match n.word(f::BINARY_OP) {
                    Some("add") => a.checked_add(b),
                    Some("sub") => a.checked_sub(b),
                    Some("mul") => a.checked_mul(b),
                    Some("div") => a.checked_div(b),
                    Some("rem") => a.checked_rem(b),
                    Some("shl") => u32::try_from(b).ok().and_then(|b| a.checked_shl(b)),
                    _ => None,
                };
                r.map_or_else(|| {
                    self.report(sc.module, "CMP-2", n, "this constant has no value: the calculation overflows or divides by zero", None);
                    Const::Error
                }, Const::Value)
            }
            _ => {
                self.report(sc.module, UNSUPPORTED, n, "this compiler only calculates with numbers and named constants in types", Some("give the value a name: `const N: usize = ..;`".into()));
                Const::Error
            }
        }
    }

    /// `T.Item`: the associated type of a parameter, `Self` or a known type.
    fn projection(&self, base: Ty, item: &str, sc: &Scope<'a>, at: &Node) -> Ty {
        // In an impl, `Self.Item` is what the impl says.
        if let Some(b) = sc.block.filter(|b| self.def(*b).kind == DefKind::Impl && Some(base) == sc.self_ty)
            && let Some(&m) = self.def(b).members.iter().find(|m| self.def(**m).name == item && self.def(**m).kind == DefKind::AssocType) {
                return self.assoc_value(m);
            }
        let found = match &*self.types.kind(base) {
            TyKind::Param(0, name) if &**name == "Self" => sc.block.and_then(|b| self.trait_with(&TraitRef { def: b, args: self.generics(b).identity(&self.types) }, item)),
            TyKind::Param(i, _) => {
                let bounds = sc.generics.params.get(*i as usize).and_then(|p| p.node).map_or(&[][..], |n| n.list(f::GENERIC_TYPE_BOUNDS));
                let paths = bounds.iter().filter(|b| b.node(f::BOUND_SIG).is_none()).filter_map(|b| b.node(f::BOUND_PATH));
                paths.filter_map(|p| self.trait_ref(p, sc, base)).find_map(|t| self.trait_with(&t, item))
            }
            _ => None,
        };
        match found {
            Some(t) => self.types.mk(TyKind::Proj(t, item.into())),
            None => {
                self.report(sc.module, "TYP-33", at, format!("no bound of `{}` has an associated type `{item}`", self.show(base)), None);
                self.types.error()
            }
        }
    }

    /// The trait itself, or the supertrait of it, that declares an associated type.
    fn trait_with(&self, t: &TraitRef, item: &str) -> Option<TraitRef> {
        let has = self.def(t.def).members.iter().any(|m| self.def(*m).name == item && self.def(*m).kind == DefKind::AssocType);
        if has { Some(t.clone()) } else { self.supertraits(t).iter().find_map(|s| self.trait_with(s, item)) }
    }

    /// The type that an impl gives an associated type.
    pub fn assoc_value(&self, m: DefId) -> Ty {
        self.def(m).node.node(f::TYPE_ALIAS_VALUE).map_or(self.types.error(), |v| self.lower(v, &self.scope(m)))
    }

    // ---- signatures ----

    pub fn sig(&self, d: DefId) -> Rc<Sig> {
        if let Some(s) = self.sigs.borrow().get(&d) {
            return s.clone();
        }
        let n = self.def(d).node;
        let sc = self.scope(d);
        let me = sc.self_ty.unwrap_or(self.types.error());
        let (mut names, mut params, mut receiver) = (Vec::new(), Vec::new(), None);
        let variadic = n.list(f::FN_PARAMS).iter().any(|p| p.kind == K::ParamMore);
        for p in n.params(f::FN_PARAMS) {
            if p.kind == K::ParamSelf {
                let (r, t) = match p.word(f::PARAM_SELF_MODE) {
                    Some("ref") => (Receiver::Ref, self.types.mk(TyKind::Ref(me))),
                    Some("ref_mut") => (Receiver::RefMut, self.types.mk(TyKind::RefMut(me))),
                    _ => (Receiver::Value, me),
                };
                receiver = Some(r);
                names.push("self".to_string());
                params.push(t);
            } else {
                names.push(p.text(f::PARAM_NAME).unwrap_or("").to_string());
                params.push(p.node(f::PARAM_TYPE).map_or(self.types.error(), |t| self.lower(t, &sc)));
            }
        }
        let foreign = self.def(d).parent.is_some_and(|p| self.def(p).kind == DefKind::Extern);
        let effects = self.effects(n.node(f::FN_EFFECTS), &sc);
        let ty = FnTy {
            params,
            fails: n.node(f::FN_FAILS).map(|t| self.lower(t, &sc)),
            effects,
            ret: n.node(f::FN_RET).map_or(self.types.unit(), |t| self.lower(t, &sc)),
            c: foreign || n.text(f::FN_ABI).is_some(),
        };
        let s = Rc::new(Sig { receiver, names, ty, variadic, is_unsafe: n.flag(f::FN_UNSAFE) || foreign && (!self.is_intrinsic(d) || has(n, f::FN_SAFETY)) });
        self.sigs.borrow_mut().insert(d, s.clone());
        s
    }

    // ---- what C has ----

    /// Whether C has a type that is passed and laid out like this one (FFI-2).
    pub fn foreign_safe(&self, t: Ty) -> bool {
        let cx = self;
        match &*cx.types.kind(t) {
            TyKind::Error | TyKind::Never | TyKind::Bool | TyKind::Float(_) | TyKind::Ptr(_) | TyKind::PtrMut(_) => true,
            // The largest are `__int128` in the compilers that there are for 64-bit processors.
            TyKind::Int(i) => matches!(i.bits(), 8 | 16 | 32 | 64 | 128),
            TyKind::Fn(s) => s.c,
            TyKind::Adt(o, args) if cx.is_lang(*o, "Option") => args[0].ty().is_some_and(|t| matches!(&*cx.types.kind(t), TyKind::Fn(s) if s.c)),
            TyKind::Adt(a, args) => match cx.layout(*a) {
                Some(Layout::C | Layout::Packed) => (0..cx.variants(*a).len() as u32).all(|v| cx.fields(*a, v, args).iter().all(|x| self.foreign_part(x.ty))),
                // Only a number. With payloads, the order of their fields is not that of C.
                Some(Layout::Tag(_)) => cx.variants(*a).iter().all(|v| v.fields.is_empty()),
                Some(Layout::Bits(_)) => true,
                None => false,
            },
            _ => false,
        }
    }
    /// The same for a field and for a static, which can be arrays too.
    pub fn foreign_part(&self, t: Ty) -> bool {
        match &*self.types.kind(t) {
            TyKind::Array(e, _) => self.foreign_part(*e),
            _ => self.foreign_safe(t),
        }
    }
    /// What to pass instead of a type that C does not have.
    pub fn foreign_hint(&self, t: Ty) -> Option<String> {
        Some(match &*self.types.kind(self.types.plain(t)) {
            TyKind::Str => "a string of C ends with a zero: `c\"text\".ptr()`, or `alloc.c.CString`; or pass a pointer and a length".into(),
            TyKind::Span(_) | TyKind::SpanMut(_) => "pass a pointer and a length".into(),
            TyKind::Ref(_) | TyKind::RefMut(_) => "pass a `Ptr` or a `PtrMut`".into(),
            TyKind::Char => "pass a `u32`, from `u32.from(c)`".into(),
            TyKind::Adt(d, _) if self.is_lang(*d, "CStr") => "pass its pointer, `s.ptr()`".into(),
            TyKind::Adt(d, _) if self.is_lang(*d, "String") => "make a `alloc.c.CString` of it, and pass its pointer".into(),
            TyKind::Adt(..) => "give it `@layout(c)`, with fields that C has too".into(),
            TyKind::Array(..) => "C passes arrays by their address: pass a `Ptr` or a `PtrMut`, or a struct with the array in it".into(),
            _ => return None,
        })
    }

    /// Whether a function is defined by foreign code (FFI-1).
    pub fn is_foreign(&self, d: DefId) -> bool {
        self.def(d).parent.is_some_and(|p| self.def(p).kind == DefKind::Extern) && !self.is_intrinsic(d)
    }

    /// Whether a function is an operation of the compiler, declared in `extern "intrinsic"`.
    pub fn is_intrinsic(&self, d: DefId) -> bool {
        self.def(d).parent.is_some_and(|p| self.def(p).node.kind == K::ExternBlock && self.def(p).node.text(f::EXTERN_BLOCK_ABI) == Some("\"intrinsic\""))
    }

    /// The variants of an enum, or a struct or union as its only variant.
    pub fn variants(&self, d: DefId) -> Rc<Vec<Variant>> {
        if let Some(v) = self.variants.borrow().get(&d) {
            return v.clone();
        }
        let n = self.def(d).node;
        let sc = self.scope(d);
        let field = |x: &'a Node, name: usize, ty: usize, public: bool| Field {
            name: x.text(name).unwrap_or("").to_string(),
            ty: x.node(ty).map_or(self.types.error(), |t| self.lower(t, &sc)),
            public,
            internal: x.kind == K::Field && x.word(f::FIELD_VIS) == Some("internal"),
        };
        let out = match n.kind {
            K::Enum => n
                .list(f::ENUM_VARIANTS)
                .iter()
                .map(|v| {
                    let payload = v.node(f::VARIANT_PAYLOAD);
                    let (fields, positional) = match payload.map(|p| (p.kind, p)) {
                        Some((K::PayloadNamed, p)) => {
                            (p.list(f::PAYLOAD_NAMED_FIELDS).iter().map(|x| field(x, f::PAYLOAD_FIELD_NAME, f::PAYLOAD_FIELD_TYPE, true)).collect(), false)
                        }
                        Some((_, p)) => {
                            let types = p.list(f::PAYLOAD_POSITIONAL_TYPES).iter().enumerate();
                            (types.map(|(i, t)| Field { name: i.to_string(), ty: self.lower(t, &sc), public: true, internal: false }).collect(), true)
                        }
                        None => (Vec::new(), true),
                    };
                    Variant { name: v.text(f::VARIANT_NAME).unwrap_or("").to_string(), fields, positional }
                })
                .collect(),
            _ => {
                let fields = n.list(if n.kind == K::Union { f::UNION_FIELDS } else { f::STRUCT_FIELDS });
                let fields = fields.iter().map(|x| field(x, f::FIELD_NAME, f::FIELD_TYPE, x.word(f::FIELD_VIS) == Some("pub"))).collect();
                vec![Variant { name: self.def(d).name.to_string(), fields, positional: false }]
            }
        };
        let out = Rc::new(out);
        self.variants.borrow_mut().insert(d, out.clone());
        out
    }

    /// The fields of a variant of a type, with the type's arguments put in. A type that contains itself has been
    /// reported (TYP-1), and one that only grows is refused where code is made for it (TYP-36). What they hold besides
    /// numbers is an error here, so that whoever follows it comes to an end.
    pub fn fields(&self, d: DefId, variant: u32, args: &[Arg]) -> Vec<Field> {
        let v = self.variants(d);
        let ends = self.is_endless(d) || args.iter().filter_map(Arg::ty).any(|t| self.types.is_huge(t, 2));
        let cut = |t: Ty| if ends && matches!(&*self.types.kind(t), TyKind::Adt(..) | TyKind::Tuple(_) | TyKind::Array(..)) { self.types.error() } else { t };
        v[variant as usize].fields.iter().map(|x| Field { ty: cut(self.norm(self.types.subst(x.ty, args), &[])), ..x.clone() }).collect()
    }
    /// Whether there is a type that contains itself. What has no size then has been said.
    pub fn has_endless(&self) -> bool {
        self.endless.get().is_some_and(|e| !e.is_empty())
    }
    /// Whether a type contains itself directly, so that it has no size.
    pub fn is_endless(&self, d: DefId) -> bool {
        self.endless.get().is_some_and(|e| e.contains(&d))
    }
    /// Looks for the types that contain themselves. Comes before everything that follows the fields of types.
    pub(crate) fn find_endless(&self) {
        let of_types = |d: &DefId| matches!(self.def(*d).kind, DefKind::Struct | DefKind::Enum | DefKind::Union) && !self.modules[self.def(*d).module].library;
        let found = self.all().filter(of_types).filter(|d| self.contains_itself(*d)).collect();
        let _ = self.endless.set(found);
    }
    /// Whether a value of a type holds another value of it directly.
    fn contains_itself(&self, d: DefId) -> bool {
        let cx = self;
        let mut stack = vec![(d, cx.generics(d).identity(&cx.types))];
        let mut seen: HashSet<Ty> = HashSet::default();
        let mut first = true;
        while let Some((x, args)) = stack.pop() {
            if x == d && !first {
                return true;
            }
            first = false;
            for i in 0..cx.variants(x).len() as u32 {
                let mut parts: Vec<Ty> = cx.fields(x, i, &args).iter().map(|x| x.ty).collect();
                while let Some(t) = parts.pop() {
                    // A type that only grows without coming back is refused where code is made for it.
                    if !seen.insert(t) || cx.types.is_huge(t, 1) {
                        continue;
                    }
                    match &*cx.types.kind(t) {
                        TyKind::Tuple(e) => parts.extend(e),
                        TyKind::Array(e, _) => parts.push(*e),
                        TyKind::Adt(y, a) => stack.push((*y, a.clone())),
                        _ => {}
                    }
                }
            }
        }
        false
    }

    /// The type of a constant or a static.
    pub fn const_type(&self, d: DefId) -> Ty {
        let n = self.def(d).node;
        let ty = n.node(if n.kind == K::Static { f::STATIC_TYPE } else { f::CONST_TYPE });
        ty.map_or(self.types.error(), |t| self.lower(t, &self.scope(d)))
    }

    /// The layout that `@layout(..)` gives a type.
    pub fn layout(&self, d: DefId) -> Option<Layout> {
        let n = self.def(d).node;
        let attrs = match n.kind {
            K::Struct => n.list(f::STRUCT_ATTRS),
            K::Enum => n.list(f::ENUM_ATTRS),
            K::Union => n.list(f::UNION_ATTRS),
            _ => return None,
        };
        let word = attrs.iter().find(|a| a.text(f::ATTR_NAME) == Some("layout"))?.list(f::ATTR_ARGS).first()?;
        let int = || Int::parse(word.list(f::ATTR_WORD_ARGS).first()?.text(f::ATTR_WORD_NAME)?);
        match word.text(f::ATTR_WORD_NAME)? {
            "c" => Some(Layout::C),
            "packed" => Some(Layout::Packed),
            "bits" => int().map(Layout::Bits),
            "tag" => int().map(Layout::Tag),
            _ => None,
        }
    }

    /// The tag of each variant of an enum (MEM-34).
    pub fn tags(&self, d: DefId) -> Vec<u128> {
        let given = |v: &Node| {
            let a = v.list(f::VARIANT_ATTRS).iter().find(|a| a.text(f::ATTR_NAME) == Some("discriminant"))?;
            parse_int(a.list(f::ATTR_ARGS).first()?.text(f::ATTR_INT_VALUE)?).map(|x| x.0)
        };
        self.def(d).node.list(f::ENUM_VARIANTS).iter().enumerate().map(|(i, v)| given(v).unwrap_or(i as u128)).collect()
    }

    // ---- implementations ----

    /// A trait that a type implements, whatever its arguments are, with a function of a name.
    pub fn trait_for(&self, d: DefId, name: &str) -> Option<DefId> {
        let has = |t: DefId| self.def(t).members.iter().any(|m| self.def(*m).name == name);
        let is_of = |i: &DefId| matches!(&*self.types.kind(self.header(*i).self_ty), TyKind::Adt(x, _) if *x == d);
        let mut found: Vec<DefId> = self.impls().of_trait.iter().filter(|(t, impls)| has(**t) && impls.iter().any(is_of)).map(|x| *x.0).collect();
        found.sort();
        found.first().copied()
    }

    fn impls(&self) -> Rc<Impls> {
        if let Some(i) = &*self.impls.borrow() {
            return i.clone();
        }
        let mut out = Impls::default();
        for d in self.all().filter(|d| self.def(*d).kind == DefKind::Trait) {
            for &m in &self.def(d).members {
                out.traits.entry(self.def(m).name.to_string()).or_default().push((d, m));
            }
        }
        for d in self.all().filter(|d| self.def(*d).kind == DefKind::Impl) {
            match &self.header(d).trait_ref {
                Some(t) => out.of_trait.entry(t.def).or_default().push(d),
                None if self.def(d).node.node(f::IMPL_TRAIT).is_none() => {
                    for &m in &self.def(d).members {
                        out.inherent.entry(self.def(m).name.to_string()).or_default().push((d, m));
                    }
                }
                None => {}
            }
        }
        let out = Rc::new(out);
        *self.impls.borrow_mut() = Some(out.clone());
        out
    }

    /// The names of all methods that belong to a type of their own.
    pub fn method_names(&self) -> Vec<String> {
        self.impls().inherent.keys().cloned().collect()
    }
    /// The public methods that take a value of a type, instead of a borrow of it, each as a call on `name`.
    pub fn consumers(&self, t: Ty, name: &str) -> Vec<String> {
        let takes = |d: DefId| self.def(d).kind == DefKind::Fn && self.def(d).node.word(f::FN_VIS) == Some("pub") && matches!(self.sig(d).receiver, Some(Receiver::Value));
        let mut names = self.method_names();
        names.sort();
        let call = |method: String| {
            let sig = self.inherent(t, &method).filter(|x| takes(x.0)).map(|x| self.sig(x.0))?;
            let fails = if sig.ty.fails.is_some() { "try " } else { "" };
            let waits = if sig.ty.effects.known & SUSPEND != 0 { "await " } else { "" };
            Some(format!("{fails}{waits}{name}.{method}({})", if sig.ty.params.len() > 1 { ".." } else { "" }))
        };
        names.into_iter().filter_map(call).collect()
    }
    /// The inherent member of a type with a name, with the arguments of its impl.
    pub fn inherent(&self, t: Ty, name: &str) -> Option<(DefId, Vec<Arg>)> {
        self.members_named(name).into_iter().find_map(|(i, m)| Some((m, self.matches(self.header(i).self_ty, t, i)?)))
    }

    /// The members of inherent impls with a name, each after its impl.
    pub fn members_named(&self, name: &str) -> Vec<(DefId, DefId)> {
        self.impls().inherent.get(name).cloned().unwrap_or_default()
    }

    /// The members of traits with a name, each after its trait.
    pub fn trait_members_named(&self, name: &str) -> Vec<(DefId, DefId)> {
        self.impls().traits.get(name).cloned().unwrap_or_default()
    }

    pub fn impls_of(&self, t: DefId) -> Vec<DefId> {
        self.impls().of_trait.get(&t).cloned().unwrap_or_default()
    }

    /// The arguments with which an impl's type is this type.
    pub fn matches(&self, pattern: Ty, t: Ty, of: DefId) -> Option<Vec<Arg>> {
        let g = self.generics(of);
        let mut found = vec![None; g.params.len()];
        if !self.unify(pattern, t, &mut found) {
            return None;
        }
        Some(found.into_iter().enumerate().map(|(i, a)| a.unwrap_or_else(|| param_arg(&self.types, i, &g.params[i]))).collect())
    }

    /// Whether the type parameter at a position of a pattern can stand for something that borrows, as far as the types
    /// around it are concerned.
    pub fn takes_borrows(&self, pattern: Ty, i: u32) -> bool {
        use TyKind as T;
        match &*self.types.kind(pattern) {
            T::Param(k, _) => *k == i,
            T::Ref(e) | T::RefMut(e) | T::Span(e) | T::SpanMut(e) | T::Array(e, _) => self.takes_borrows(*e, i),
            T::Tuple(e) => e.iter().any(|t| self.takes_borrows(*t, i)),
            T::Adt(d, args) => self.any_arg(*d, args, |p| p.reference, |t| self.takes_borrows(t, i)),
            _ => false,
        }
    }

    /// Finds arguments for the parameters in `pattern` that make it `t`.
    pub fn unify(&self, pattern: Ty, t: Ty, found: &mut Vec<Option<Arg>>) -> bool {
        use TyKind as T;
        if pattern == t && !self.mentions_parameters(pattern) {
            return true;
        }
        let set = |found: &mut Vec<Option<Arg>>, i: u32, a: Arg| learned(found, i, a);
        let args = |a: &[Arg], b: &[Arg], found: &mut Vec<Option<Arg>>| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| self.unify_arg(x, y, found));
        match (&*self.types.kind(pattern), &*self.types.kind(t)) {
            (T::Error, _) | (_, T::Error) => true,
            (T::Param(i, _), _) => set(found, *i, Arg::Ty(t)),
            (T::Tuple(a), T::Tuple(b)) => a.len() == b.len() && a.iter().zip(b).all(|(x, y)| self.unify(*x, *y, found)),
            (T::Array(a, n), T::Array(b, m)) => {
                self.unify(*a, *b, found)
                    && match n {
                        Const::Param(i, _) => set(found, *i, Arg::Const(m.clone())),
                        n => n == m,
                    }
            }
            (T::Span(a), T::Span(b)) | (T::SpanMut(a), T::SpanMut(b)) | (T::Ref(a), T::Ref(b)) | (T::RefMut(a), T::RefMut(b)) => self.unify(*a, *b, found),
            (T::Ptr(a), T::Ptr(b)) | (T::PtrMut(a), T::PtrMut(b)) | (T::Static(a), T::Static(b)) => self.unify(*a, *b, found),
            // `static T` also stands for the types that borrow nothing.
            (T::Static(a), _) if !self.is_ref(t, &Generics::default()) => self.unify(*a, t, found),
            // What is behind something `static` is so too.
            (T::Ref(a) | T::Span(a), T::Static(b)) => match (&*self.types.kind(pattern), &*self.types.kind(*b)) {
                (T::Ref(_), T::Ref(x)) | (T::Span(_), T::Span(x)) => self.unify(*a, if self.is_ref(*x, &Generics::default()) { self.spread(*x, &[]) } else { *x }, found),
                _ => self.unify(pattern, *b, found),
            },
            (_, T::Static(b)) => self.unify(pattern, *b, found),
            (T::Adt(a, x), T::Adt(b, y)) => a == b && args(x, y, found),
            (T::Dyn(a), T::Dyn(b)) => a.def == b.def && args(&a.args, &b.args, found),
            // What a projection is may follow from other parts; it is checked afterwards.
            (T::Proj(..), _) => true,
            (T::Fn(a), T::Fn(b)) | (T::Callable(a), T::Callable(b)) => self.unify_fn(a, b, found),
            (T::Callable(a), T::Ref(c)) => match &*self.types.kind(*c) {
                T::Fn(b) => self.unify_fn(a, b, found),
                T::Closure(c, args) => self.unify_fn(a, &self.closure_sig(*c, args), found),
                _ => false,
            },
            _ => false,
        }
    }

    /// The same for one argument of a type or a trait.
    pub fn unify_arg(&self, pattern: &Arg, a: &Arg, found: &mut Vec<Option<Arg>>) -> bool {
        match (pattern, a) {
            (Arg::Ty(x), Arg::Ty(y)) => self.unify(*x, *y, found),
            (Arg::Const(Const::Param(i, _)), Arg::Const(_)) => learned(found, *i, a.clone()),
            (Arg::Effects(e), Arg::Effects(_)) if e.known == 0 && e.params.len() == 1 => learned(found, e.params[0].0, a.clone()),
            (x, y) => x == y,
        }
    }

    /// Whether a type depends on a generic parameter of any kind.
    pub fn mentions_parameters(&self, t: Ty) -> bool {
        use TyKind as T;
        let open = |a: &Arg| match a {
            Arg::Ty(_) => false,
            Arg::Const(c) => matches!(c, Const::Param(..)),
            Arg::Effects(e) => !e.params.is_empty(),
        };
        self.types.any(t, &mut |k| match k {
            T::Param(..) | T::Array(_, Const::Param(..)) => true,
            T::Fn(s) | T::Callable(s) => !s.effects.params.is_empty(),
            T::Adt(_, a) | T::Closure(_, a) => a.iter().any(open),
            T::Dyn(r) | T::Proj(r, _) => r.args.iter().any(open),
            _ => false,
        })
    }

    pub fn unify_fn(&self, a: &FnTy, b: &FnTy, found: &mut Vec<Option<Arg>>) -> bool {
        let same = a.params.len() == b.params.len()
            && a.c == b.c
            && a.params.iter().zip(&b.params).all(|(x, y)| self.unify(*x, *y, found))
            && (self.types.kind(b.ret).as_ref() == &TyKind::Never || self.unify(a.ret, b.ret, found))
            && match (a.fails, b.fails) {
                (Some(x), Some(y)) => self.unify(x, y, found),
                (x, y) => x == y,
            };
        // An effect parameter becomes the effects that the pattern does not name (EFF-10).
        if let [p] = &a.effects.params[..] {
            let mut rest = Effects { known: b.effects.known & !a.effects.known, ..b.effects.clone() };
            if let Some(slot) = found.get_mut(p.0 as usize) {
                if let Some(Arg::Effects(old)) = slot {
                    rest.add(old);
                }
                *slot = Some(Arg::Effects(rest));
            }
        }
        same
    }

    /// The signature of a closure, with the arguments of the function around it put in.
    pub fn closure_sig(&self, c: u32, args: &[Arg]) -> FnTy {
        self.types.subst_fn(&self.closures.borrow()[c as usize].ty, args)
    }

    /// Effects with those of the types in them that are known (EFF-21).
    pub fn settled(&self, e: &Effects, env: &[Pred]) -> Effects {
        if e.of.is_empty() { e.clone() } else { self.settled_within(e, env, &mut Vec::new()) }
    }

    fn settled_within(&self, e: &Effects, env: &[Pred], within: &mut Vec<Ty>) -> Effects {
        let mut out = Effects { of: Vec::new(), ..e.clone() };
        for (t, name) in &e.of {
            let t = self.types.plain(self.norm(*t, env));
            if within.contains(&t) {
                continue;
            }
            within.push(t);
            match &*self.types.kind(t) {
                // What a bound says of a parameter that is called, if it does not leave that to who gives it.
                TyKind::Param(_, name) => match env.iter().find_map(|p| if let Pred::Call(x, _, sig) = p { (*x == t).then_some(sig) } else { None }) {
                    Some(sig) if !sig.effects.of.iter().any(|(x, _)| self.types.plain(*x) == t) => out.add(&self.called(&sig.effects, env, within)),
                    _ => out.add(&Effects { of: vec![(t, name.clone())], ..Effects::default() }),
                },
                TyKind::Proj(..) => out.add(&Effects { of: vec![(t, if &**name == "Self" { name.clone() } else { self.show(t).into() })], ..Effects::default() }),
                TyKind::Ref(x) | TyKind::RefMut(x) => {
                    let inner = Effects { of: vec![(*x, name.clone())], ..Effects::default() };
                    out.add(&self.settled_within(&inner, env, within));
                }
                TyKind::Fn(s) | TyKind::Callable(s) => out.add(&self.called(&s.effects, env, within)),
                TyKind::Closure(c, args) => out.add(&self.called(&self.closure_sig(*c, args).effects, env, within)),
                _ => {
                    for r in self.varying(t, env) {
                        let Some(Proof::Impl(i, args)) = self.prove(&r, env) else { continue };
                        for &m in self.def(i).members.iter().filter(|m| self.def(**m).kind == DefKind::Fn) {
                            let own = self.types.subst_effects(&self.sig(m).ty.effects, &args);
                            out.add(&self.called(&own, env, within));
                        }
                    }
                }
            }
            within.pop();
        }
        out
    }

    /// What someone who calls this without waiting gets: nothing that pauses can be called there (EFF-8).
    fn called(&self, e: &Effects, env: &[Pred], within: &mut Vec<Ty>) -> Effects {
        let e = self.settled_within(e, env, within);
        Effects { known: e.known & !SUSPEND, ..e }
    }

    /// The traits of a type whose methods may do what each implementation says.
    fn varying(&self, t: Ty, env: &[Pred]) -> Vec<TraitRef> {
        let says = |d: DefId| self.def(d).node.node(f::FN_EFFECTS).is_some_and(|e| e.texts(f::EFFECTS_NAMES).iter().any(|n| n == "Self"));
        let traits = self.varying.get_or_init(|| self.impls().of_trait.keys().copied().filter(|t| self.def(*t).members.iter().any(|m| self.def(*m).node.kind == K::Fn && says(*m))).collect());
        let mut out = Vec::new();
        for &def in traits {
            if self.generics(def).params.len() == 1 {
                let r = TraitRef { def, args: vec![Arg::Ty(t)] };
                if self.prove(&r, env).is_some() {
                    out.push(r);
                }
                continue;
            }
            for i in self.impls_of(def) {
                out.extend(self.applied(i, t, env));
            }
        }
        out
    }

    /// Whether a type implements a trait, and why, given what bounds say.
    pub fn prove(&self, t: &TraitRef, env: &[Pred]) -> Option<Proof> {
        self.prove_within(t, env, 0)
    }

    fn prove_within(&self, t: &TraitRef, env: &[Pred], depth: usize) -> Option<Proof> {
        if depth > 64 {
            return None; // an endless chain of bounds proves nothing
        }
        let given = self.norm(t.self_ty(), env);
        let me = self.types.plain(given);
        if self.types.has_error(me) {
            return Some(Proof::Builtin);
        }
        let rest = t.args[1..].iter().map(|a| if let Arg::Ty(x) = a { Arg::Ty(self.norm(*x, env)) } else { a.clone() });
        let t = &TraitRef { def: t.def, args: std::iter::once(Arg::Ty(me)).chain(rest).collect() };
        if env.iter().any(|p| matches!(p, Pred::Trait(x) if x == t)) {
            return Some(Proof::Bound);
        }
        if let Some(p) = self.builtin(t, me, env, depth) {
            return p.then_some(Proof::Builtin);
        }
        if let TyKind::Proj(r, name) = &*self.types.kind(me)
            && self.assoc_bounds(r, name, me).contains(t) {
                return Some(Proof::Bound);
            }
        if let TyKind::Dyn(x) = &*self.types.kind(me)
            && std::iter::once(x).chain(&self.supertraits(x)).any(|s| s.def == t.def && s.args[1..] == t.args[1..]) {
                return Some(Proof::Builtin);
            }
        if let Some(p) = self.prove_by_impl(t, env, depth) {
            return Some(p);
        }
        // An implementation for all types of some kind can be one for a `static` one of them, whose parts are `static`.
        if given != me {
            let t = TraitRef { def: t.def, args: std::iter::once(Arg::Ty(given)).chain(t.args[1..].iter().cloned()).collect() };
            if let Some(p) = self.prove_by_impl(&t, env, depth) {
                return Some(p);
            }
        }
        // A collection of borrows can be made of `static` ones as well.
        if self.def(t.def).name == "FromIterator" && self.modules[self.def(t.def).module].library {
            let looser = TraitRef { def: t.def, args: std::iter::once(t.args[0].clone()).chain(t.args[1..].iter().map(|a| a.ty().map_or(a.clone(), |x| Arg::Ty(self.looser(x))))).collect() };
            if looser != *t {
                return self.prove_within(&looser, env, depth + 1);
            }
        }
        None
    }

    fn prove_by_impl(&self, t: &TraitRef, env: &[Pred], depth: usize) -> Option<Proof> {
        for &i in self.impls().of_trait.get(&t.def).into_iter().flatten() {
            let h = self.header(i);
            let g = self.generics(i);
            let mut found = vec![None; g.params.len()];
            let header = h.trait_ref.as_ref().expect("an impl of a trait");
            let fits = header.args.iter().zip(&t.args).all(|(a, b)| self.unify_arg(a, b, &mut found));
            if !fits {
                continue;
            }
            self.learn_equal(i, &mut found, env);
            let args: Vec<Arg> = found.into_iter().enumerate().map(|(i, a)| a.unwrap_or_else(|| param_arg(&self.types, i, &g.params[i]))).collect();
            // An implementation for types that borrow nothing says nothing about others.
            if g.params.iter().zip(&args).any(|(p, a)| p.kind == GKind::Type && !p.reference && a.ty().is_some_and(|t| self.borrows(t, env))) {
                continue;
            }
            let bounds_hold = self.preds(i).iter().all(|p| match p {
                Pred::Trait(p) => self.prove_within(&self.types.subst_trait(p, &args), env, depth + 1).is_some(),
                Pred::Equal(r, name, want) => {
                    let r = self.types.subst_trait(r, &args);
                    let (is, wanted) = (self.norm(self.types.mk(TyKind::Proj(r, name.clone())), env), self.norm(self.types.subst(*want, &args), env));
                    is == wanted || crate::check::says_more(self, is, wanted) && self.only_taken(i, p)
                }
                Pred::Call(x, kind, sig) => self.can_be_called(self.types.subst(*x, &args), *kind, &self.types.subst_fn(sig, &args), env),
                Pred::Ref(_) => true,
            });
            if bounds_hold {
                return Some(Proof::Impl(i, args));
            }
        }
        None
    }

    /// A type without what it says about being `static`.
    pub fn looser(&self, t: Ty) -> Ty {
        let t = self.types.plain(t);
        self.types.map(t, &mut |x| self.looser(x), &mut Const::clone, &mut Effects::clone)
    }

    /// Whether a function or an implementation with a bound `I.Item = T` only takes values of `I.Item`, so that these may say
    /// more than `T` does: it names the type nowhere else, and no method of the trait gets one.
    pub fn only_taken(&self, of: DefId, bound: &Pred) -> bool {
        let Pred::Equal(r, name, _) = bound else { return false };
        let names = |t: Ty| self.types.any(t, &mut |k| matches!(k, TyKind::Proj(x, n) if x == r && n == name));
        let in_sig = |m: DefId| {
            let sig = self.sig(m);
            sig.ty.params.iter().any(|t| names(*t)) || names(sig.ty.ret)
        };
        let elsewhere = |d: DefId| {
            self.preds(d).iter().any(|p| match p {
                Pred::Trait(x) => x.args.iter().any(|a| a.ty().is_some_and(names)),
                Pred::Call(t, _, sig) => names(*t) || sig.params.iter().any(|t| names(*t)) || names(sig.ret),
                Pred::Equal(x, n, t) => names(*t) || (x != r || n != name) && x.args.iter().any(|a| a.ty().is_some_and(names)),
                Pred::Ref(_) => false,
            })
        };
        let members: Vec<DefId> = if self.def(of).kind == DefKind::Impl { self.def(of).members.clone() } else { Vec::new() };
        if elsewhere(of) || self.def(of).kind == DefKind::Fn && in_sig(of) || members.iter().any(|m| match self.def(*m).kind {
            DefKind::Fn => in_sig(*m) || elsewhere(*m),
            DefKind::AssocType => names(self.assoc_value(*m)),
            _ => false,
        }) {
            return false;
        }
        let own = |k: &TyKind| matches!(k, TyKind::Proj(x, n) if x.def == r.def && n == name);
        self.def(r.def).members.iter().filter(|m| self.def(**m).kind == DefKind::Fn).all(|m| !self.sig(*m).ty.params.iter().any(|t| self.types.any(*t, &mut |k| own(k))))
    }

    /// How a value of a type can be called, given what bounds say.
    pub fn callable(&self, t: Ty, env: &[Pred]) -> Option<(CallKind, FnTy)> {
        let t = self.types.plain(t);
        match &*self.types.kind(t) {
            TyKind::Fn(s) | TyKind::Callable(s) => Some((CallKind::Fn, (**s).clone())),
            TyKind::Closure(c, args) => Some((self.closures.borrow()[*c as usize].kind, self.closure_sig(*c, args))),
            _ => env.iter().find_map(|p| match p {
                Pred::Call(x, kind, sig) if *x == t => Some((*kind, sig.clone())),
                _ => None,
            }),
        }
    }

    pub fn norm_fn(&self, x: &FnTy, env: &[Pred]) -> FnTy {
        FnTy {
            params: x.params.iter().map(|t| self.norm(*t, env)).collect(),
            fails: x.fails.map(|t| self.norm(t, env)),
            ret: self.norm(x.ret, env),
            effects: self.settled(&x.effects, env),
            c: x.c,
        }
    }

    /// How something can be called, as far as that is no less than what is wanted: what never returns or gives something
    /// `static` can stand for others, what takes any borrow takes a `static` one, and what a parameter does is what its name says in a list of effects.
    pub fn as_wanted(&self, t: Ty, mut actual: FnTy, want: &FnTy) -> FnTy {
        if *self.types.kind(actual.ret) == TyKind::Never || crate::check::says_more(self, actual.ret, want.ret) {
            actual.ret = want.ret;
        }
        if actual.params.len() == want.params.len() {
            for (has, gets) in actual.params.iter_mut().zip(&want.params) {
                if crate::check::says_more(self, *gets, *has) {
                    *has = *gets;
                }
            }
        }
        if want.effects.of.iter().any(|(x, _)| self.types.plain(*x) == self.types.plain(t)) {
            actual.effects = Effects::default();
        }
        actual
    }

    /// Whether an implementation for what can be called in some way is one for this type.
    fn can_be_called(&self, t: Ty, kind: CallKind, sig: &FnTy, env: &[Pred]) -> bool {
        if self.types.has_error(t) {
            return true;
        }
        let Some((have, actual)) = self.callable(t, env) else { return false };
        let (actual, want) = (self.norm_fn(&actual, env), self.norm_fn(sig, env));
        have <= kind && crate::check::fits(&self.as_wanted(t, actual, &want), &want)
    }

    /// `I.Item = &T` tells what `T` is, once `I` is known.
    pub fn learn_equal(&self, i: DefId, found: &mut Vec<Option<Arg>>, env: &[Pred]) {
        for p in self.preds(i).iter() {
            if let Pred::Equal(r, name, t) = p {
                let so_far: Vec<Arg> = found.iter().map(|a| a.clone().unwrap_or(Arg::Ty(self.types.error()))).collect();
                let is = self.norm(self.types.mk(TyKind::Proj(self.types.subst_trait(r, &so_far), name.clone())), env);
                if !self.types.has_error(is) {
                    self.unify(*t, is, found);
                }
            }
        }
    }

    /// The trait of an implementation for a type, with the arguments that it has there, if the type is one of those
    /// that it is for. An argument that its type alone does not say is `OPEN`.
    pub fn applied(&self, i: DefId, t: Ty, env: &[Pred]) -> Option<TraitRef> {
        let (h, g) = (self.header(i), self.generics(i));
        let mut found = vec![None; g.params.len()];
        if !self.unify(h.self_ty, t, &mut found) {
            return None;
        }
        self.learn_equal(i, &mut found, env);
        let known = found.iter().all(Option::is_some);
        let args: Vec<Arg> = found.into_iter().enumerate().map(|(i, a)| a.unwrap_or_else(|| param_arg(&self.types, OPEN as usize, &g.params[i]))).collect();
        let r = self.types.subst_trait(h.trait_ref.as_ref()?, &args);
        (!known || self.prove(&r, env).is_some()).then_some(r)
    }

    /// Whether a part of an argument is still `OPEN`.
    pub fn is_open(&self, a: &Arg) -> bool {
        let number = |c: &Const| matches!(c, Const::Param(OPEN, _));
        let effects = |e: &Effects| e.params.iter().any(|p| p.0 == OPEN);
        let one = |a: &Arg| match a {
            Arg::Ty(_) => false,
            Arg::Const(c) => number(c),
            Arg::Effects(e) => effects(e),
        };
        one(a) || a.ty().is_some_and(|t| self.types.any(t, &mut |k| match k {
            TyKind::Param(OPEN, _) => true,
            TyKind::Array(_, c) => number(c),
            TyKind::Fn(s) | TyKind::Callable(s) => effects(&s.effects),
            TyKind::Adt(_, a) | TyKind::Closure(_, a) => a.iter().any(one),
            TyKind::Dyn(r) | TyKind::Proj(r, _) => r.args.iter().any(one),
            _ => false,
        }))
    }

    /// What a trait says about an associated type of an implementation.
    pub fn assoc_bounds(&self, r: &TraitRef, name: &str, me: Ty) -> Vec<TraitRef> {
        let Some(&m) = self.def(r.def).members.iter().find(|m| self.def(**m).name == name) else { return Vec::new() };
        let sc = self.scope(m);
        let mut out = Vec::new();
        for b in self.def(m).node.list(f::ASSOC_TYPE_BOUNDS) {
            self.bound(b, self.types.error(), &sc, &mut out);
        }
        let mut found = Vec::new();
        for p in out {
            if let Pred::Trait(t) = p {
                let mut t = self.types.subst_trait(&t, &r.args);
                t.args[0] = Arg::Ty(me);
                found.extend(self.supertraits(&t));
                found.push(t);
            }
        }
        found
    }

    /// Whether a type is a ref type (TYP-28).
    pub fn is_ref(&self, t: Ty, g: &Generics) -> bool {
        self.is_ref_where(t, &|i| g.params.get(i as usize).is_some_and(|p| p.reference))
    }
    /// The same, given what is known about the type parameters.
    pub fn borrows(&self, t: Ty, env: &[Pred]) -> bool {
        self.is_ref_where(t, &|i| env.contains(&Pred::Ref(i)))
    }
    fn is_ref_where(&self, t: Ty, param: &dyn Fn(u32) -> bool) -> bool {
        use TyKind as T;
        match &*self.types.kind(t) {
            T::Ref(_) | T::RefMut(_) | T::Span(_) | T::SpanMut(_) | T::Str | T::Callable(_) => true,
            T::Tuple(e) => e.iter().any(|t| self.is_ref_where(*t, param)),
            T::Array(e, _) => self.is_ref_where(*e, param),
            T::Param(i, _) => param(*i),
            T::Proj(r, name) => self.def(r.def).members.iter().any(|m| self.def(*m).name == &**name && self.def(*m).node.kind == K::AssocType && self.def(*m).node.flag(f::ASSOC_TYPE_REF)),
            T::Closure(c, args) => {
                let captures = self.closures.borrow()[*c as usize].captures.clone();
                captures.iter().any(|t| self.is_ref_where(self.types.subst(*t, args), param))
            }
            T::Adt(d, args) => self.is_ref_type(*d) || self.any_arg(*d, args, |p| p.reference, |t| self.is_ref_where(t, param)),
            _ => false,
        }
    }

    /// Whether a type is linear (TYP-31).
    pub fn is_linear(&self, t: Ty, g: &Generics) -> bool {
        use TyKind as T;
        match &*self.types.kind(t) {
            T::Tuple(e) => e.iter().any(|t| self.is_linear(*t, g)),
            T::Array(e, _) => self.is_linear(*e, g),
            T::Param(i, _) => g.params.get(*i as usize).is_some_and(|p| p.linear),
            T::Closure(c, _) => self.closures.borrow()[*c as usize].captures.iter().any(|t| self.is_linear(*t, g)),
            T::Adt(d, args) => self.is_linear_type(*d) || self.any_arg(*d, args, |p| p.linear, |t| self.is_linear(t, g)),
            _ => false,
        }
    }
    /// The type in a type of which no value may be there while a task waits (CON-26), and the reason. Of a type
    /// parameter, nothing is known.
    pub fn must_end(&self, t: Ty) -> Option<(Ty, String)> {
        fn look(cx: &Cx, t: Ty, seen: &mut Vec<Ty>) -> Option<(Ty, String)> {
            let t = cx.types.plain(t);
            if seen.contains(&t) {
                return None;
            }
            seen.push(t);
            let parts: Vec<Ty> = match &*cx.types.kind(t) {
                TyKind::Tuple(e) => e.clone(),
                TyKind::Array(e, _) => vec![*e],
                TyKind::Closure(c, args) => cx.closures.borrow()[*c as usize].captures.iter().map(|t| cx.types.subst(*t, args)).collect(),
                TyKind::Adt(d, args) => {
                    if let Some(reason) = cx.attribute_text(*d, "must_not_suspend") {
                        return Some((t, reason));
                    }
                    let own = (0..cx.variants(*d).len() as u32).flat_map(|v| cx.fields(*d, v, args)).map(|f| f.ty);
                    args.iter().filter_map(Arg::ty).chain(own).collect()
                }
                _ => return None,
            };
            parts.into_iter().find_map(|t| look(cx, t, seen))
        }
        look(self, t, &mut Vec::new())
    }
    fn any_arg(&self, d: DefId, args: &[Arg], which: impl Fn(&GParam) -> bool, test: impl Fn(Ty) -> bool) -> bool {
        self.generics(d).params.iter().zip(args).any(|(p, a)| which(p) && a.ty().is_some_and(&test))
    }
    /// Whether a struct or an enum is declared `ref`.
    pub fn is_ref_type(&self, d: DefId) -> bool {
        matches!(self.modifier(d), Some("ref" | "ref_linear"))
    }
    /// Whether a struct or an enum is declared `linear`.
    pub fn is_linear_type(&self, d: DefId) -> bool {
        matches!(self.modifier(d), Some("linear" | "ref_linear"))
    }
    fn modifier(&self, d: DefId) -> Option<&'static str> {
        let n = self.def(d).node;
        match n.kind {
            K::Struct => n.word(f::STRUCT_MODIFIER),
            K::Enum => n.word(f::ENUM_MODIFIER),
            _ => None,
        }
    }

    /// The dependence clauses of a function.
    pub fn clauses(&self, d: DefId) -> Clauses {
        let n = self.def(d).node;
        Clauses::read(n.list(f::FN_PARAMS), n.node(f::FN_RET_DEPS), &self.sig(d).names)
    }

    /// Whether a type has `@derive(Trait)`.
    pub fn derives(&self, d: DefId, t: DefId) -> bool {
        let n = self.def(d).node;
        let attrs = match n.kind {
            K::Struct => n.list(f::STRUCT_ATTRS),
            K::Enum => n.list(f::ENUM_ATTRS),
            K::Union => n.list(f::UNION_ATTRS),
            _ => return false,
        };
        let words = attrs.iter().filter(|a| a.text(f::ATTR_NAME) == Some("derive")).flat_map(|a| a.list(f::ATTR_ARGS));
        words.filter_map(|w| if w.kind == K::AttrWord { w.text(f::ATTR_WORD_NAME) } else { None }).any(|w| self.is_lang(t, w))
    }

    /// Whether the language itself says something about a trait and such types, and not only implementations.
    pub fn decides(&self, def: DefId, t: Ty) -> bool {
        self.builtin(&TraitRef { def, args: vec![Arg::Ty(t)] }, t, &[], 0).is_some()
    }

    /// What the language says about its own types and traits. `None` leaves the question to impls.
    fn builtin(&self, t: &TraitRef, me: Ty, env: &[Pred], depth: usize) -> Option<bool> {
        use TyKind as T;
        let name = self.lang.iter().find(|x| *x.1 == t.def).map(|x| *x.0)?;
        let all = |ts: &[Ty]| ts.iter().all(|x| self.prove_within(&TraitRef { def: t.def, args: vec![Arg::Ty(*x)] }, env, depth + 1).is_some());
        let kind = self.types.kind(me);
        match name {
            "Copy" => Some(match &*kind {
                T::Bool | T::Char | T::Int(_) | T::Float(_) | T::Str | T::Never | T::Span(_) | T::Ref(_) | T::Ptr(_) | T::PtrMut(_) | T::Fn(_) | T::Callable(_) => true,
                T::Tuple(e) => all(e),
                T::Array(e, _) => all(&[*e]),
                T::Adt(d, args) => {
                    let count = self.variants(*d).len() as u32;
                    self.derives(*d, t.def) && (0..count).all(|v| all(&self.fields(*d, v, args).iter().map(|x| x.ty).collect::<Vec<_>>()))
                }
                _ => false,
            }),
            "Clone" => match &*kind {
                T::Adt(..) | T::Param(..) | T::Proj(..) | T::Closure(..) => None,
                T::Tuple(e) => Some(all(e)),
                T::Array(e, _) => Some(all(&[*e])),
                _ => Some(!matches!(&*kind, T::RefMut(_) | T::SpanMut(_) | T::Dyn(_))),
            },
            "PartialEq" | "PartialOrd" | "Eq" | "Ord" | "Hash" => match &*kind {
                T::Int(_) | T::Char | T::Bool | T::Str => Some(true),
                T::Float(_) => Some(name.starts_with("Partial")),
                T::Tuple(e) => Some(all(e)),
                T::Array(e, _) | T::Span(e) | T::Ref(e) => Some(all(&[*e])),
                T::Ptr(_) | T::PtrMut(_) => Some(matches!(name, "PartialEq" | "Eq")),
                T::Adt(..) | T::Param(..) | T::Proj(..) => None,
                _ => Some(false),
            },
            "Format" => match &*kind {
                T::Int(_) | T::Float(_) | T::Bool | T::Char | T::Str => Some(true),
                T::Ref(e) | T::RefMut(e) | T::Array(e, _) | T::Span(e) => Some(all(&[*e])),
                T::Tuple(e) => Some(all(e)),
                T::Adt(..) | T::Param(..) | T::Proj(..) => None,
                _ => Some(false),
            },
            "Default" => match &*kind {
                T::Int(_) | T::Float(_) | T::Bool | T::Ptr(_) | T::PtrMut(_) => Some(true),
                T::Tuple(e) => Some(all(e)),
                T::Array(e, _) => Some(all(&[*e])),
                T::Adt(..) | T::Param(..) | T::Proj(..) => None,
                _ => Some(false),
            },
            "ForeignFn" => match &*kind {
                T::Param(..) | T::Proj(..) => None,
                T::Fn(f) => Some(f.c),
                _ => Some(false),
            },
            "Send" | "Sync" => match self.parts_to_send(t, me) {
                Parts::Never => Some(false),
                Parts::Elsewhere => None,
                Parts::All(parts) => {
                    // A type that holds others of its own kind can be sent if nothing else is against it.
                    if self.sending.borrow().contains(t) {
                        return Some(true);
                    }
                    self.sending.borrow_mut().push(t.clone());
                    let done = parts.iter().all(|p| self.prove_within(p, env, depth + 1).is_some());
                    self.sending.borrow_mut().pop();
                    Some(done)
                }
            },
            _ => None,
        }
    }

    /// What has to hold so that values of a type can go to another thread, or be used by several (CON-3).
    fn parts_to_send(&self, t: &TraitRef, me: Ty) -> Parts {
        use TyKind as T;
        let same = |e: &Ty| TraitRef { def: t.def, args: vec![Arg::Ty(*e)] };
        let shared = |e: &Ty| self.lang("Sync").map(|def| TraitRef { def, args: vec![Arg::Ty(*e)] });
        let send = self.is_lang(t.def, "Send");
        Parts::All(match &*self.types.kind(me) {
            // Nobody knows who else uses what they lead to.
            T::Ptr(_) | T::PtrMut(_) | T::Callable(_) => return Parts::Never,
            T::Tuple(e) => e.iter().map(same).collect(),
            T::Array(e, _) | T::SpanMut(e) | T::RefMut(e) | T::Static(e) => vec![same(e)],
            T::Span(e) | T::Ref(e) => shared(e).into_iter().collect(),
            T::Closure(c, args) => {
                let captures = self.closures.borrow()[*c as usize].captures.clone();
                captures.iter().map(|x| same(&self.types.subst(*x, args))).collect()
            }
            T::Dyn(r) => {
                let (sends, shares) = self.types.marked(r);
                return if if send { sends } else { shares } { Parts::All(Vec::new()) } else { Parts::Never };
            }
            T::Adt(d, args) => {
                // An `unsafe impl` decides; without one, the fields do.
                if self.impls().of_trait.get(&t.def).into_iter().flatten().any(|i| self.matches(self.header(*i).self_ty, me, *i).is_some()) {
                    return Parts::Elsewhere;
                }
                if self.is_lang(*d, "Interior") && !send {
                    return Parts::Never;
                }
                let count = self.variants(*d).len() as u32;
                (0..count).flat_map(|v| self.fields(*d, v, args)).map(|x| same(&x.ty)).collect()
            }
            T::Param(..) | T::Proj(..) => return Parts::Elsewhere,
            _ => Vec::new(),
        })
    }
    /// The part of a type that keeps it from being `Send` or `Sync`, with the one of the two that it is not.
    pub fn unsent(&self, t: &TraitRef, env: &[Pred]) -> TraitRef {
        let me = self.types.plain(self.norm(t.self_ty(), env));
        let t = TraitRef { def: t.def, args: vec![Arg::Ty(me)] };
        let parts = match self.parts_to_send(&t, me) {
            Parts::All(parts) => parts,
            Parts::Never => Vec::new(),
            // What the implementation asks for.
            Parts::Elsewhere => {
                let found = self.impls().of_trait.get(&t.def).into_iter().flatten().find_map(|i| Some((*i, self.matches(self.header(*i).self_ty, me, *i)?)));
                let asked = found.map(|(i, args)| self.preds(i).iter().filter_map(|p| if let Pred::Trait(p) = p { Some(self.types.subst_trait(p, &args)) } else { None }).collect());
                asked.unwrap_or_default()
            }
        };
        let Some(p) = parts.iter().find(|p| self.prove(p, env).is_none()) else { return t };
        if !self.is_lang(p.def, "Send") && !self.is_lang(p.def, "Sync") {
            return t;
        }
        let inner = self.unsent(p, env);
        // What a type of the library is made of says nothing to those who use it, unless they have given it.
        let kind = self.types.kind(inner.self_ty());
        match &*self.types.kind(me) {
            TyKind::Adt(d, args) if self.modules[self.def(*d).module].library && !args.iter().any(|a| a.ty().is_some_and(|x| self.types.any(x, &mut |k| *k == *kind))) => t,
            _ => inner,
        }
    }

    pub fn is_copy(&self, t: Ty, env: &[Pred]) -> bool {
        // What is there for ever can still be exclusive, or own something.
        let t = self.types.plain(t);
        self.lang("Copy").is_some_and(|d| self.prove(&TraitRef { def: d, args: vec![Arg::Ty(t)] }, env).is_some())
    }

    /// The type of those values of this one whose borrows are all of static data. For what is made of parts, it is made of
    /// such parts: `static (str, u32)` is `(static str, u32)`, and `static Vec[str]` is `Vec[static str]` (TYP-29).
    fn spread(&self, t: Ty, env: &[Pred]) -> Ty {
        let part = |x: Ty| if self.borrows(x, env) { self.spread(x, env) } else { x };
        match &*self.types.kind(t) {
            TyKind::Static(_) => t,
            TyKind::Tuple(all) => self.types.mk(TyKind::Tuple(all.iter().map(|x| part(*x)).collect())),
            TyKind::Array(e, n) => self.types.mk(TyKind::Array(part(*e), n.clone())),
            TyKind::Adt(d, args) if !matches!(self.modifier(*d), Some("ref" | "ref_linear")) && (0..args.len()).all(|i| !args[i].ty().is_some_and(|x| self.borrows(x, env)) || self.covariant(*d, i)) => {
                let args = args.iter().map(|a| if let Arg::Ty(x) = a { Arg::Ty(part(*x)) } else { a.clone() }).collect();
                self.types.mk(TyKind::Adt(*d, args))
            }
            _ => self.types.mk(TyKind::Static(t)),
        }
    }

    /// Whether a value of a generic type can stand for one whose argument at this place says less: nobody can put anything
    /// into it afterwards that lasts less long, and it takes nothing of that type.
    pub fn covariant(&self, d: DefId, i: usize) -> bool {
        if ["Vec", "Box", "Rc", "Arc"].iter().any(|n| self.is_lang(d, n)) {
            return i == 0;
        }
        // These own what their pointers lead to, as a list does.
        const OWNERS: [&str; 7] = ["IntoIter", "VecDeque", "HashMap", "HashSet", "BTreeMap", "BTreeSet", "BinaryHeap"];
        if self.modules[self.def(d).module].library && OWNERS.contains(&self.def(d).name) {
            return true;
        }
        if let Some(v) = self.covariance.borrow().get(&(d, i)) {
            return *v;
        }
        // One inside of itself changes nothing.
        self.covariance.borrow_mut().insert((d, i), true);
        // An argument that no field has is there for the bounds, which connect it to another one.
        let named = |t: Ty| self.types.any(t, &mut |k| matches!(k, TyKind::Param(j, _) if *j == i as u32));
        let holds = !self.is_lang(d, "Interior")
            && self.def(d).kind != DefKind::Union
            && self.variants(d).iter().flat_map(|v| &v.fields).all(|f| self.only_given(f.ty, i as u32))
            && self.variants(d).iter().flat_map(|v| &v.fields).any(|f| named(f.ty));
        self.covariance.borrow_mut().insert((d, i), holds);
        holds
    }
    fn only_given(&self, t: Ty, i: u32) -> bool {
        match &*self.types.kind(t) {
            TyKind::Param(..) => true,
            TyKind::Ref(x) | TyKind::Span(x) | TyKind::Static(x) | TyKind::Array(x, _) => self.only_given(*x, i),
            TyKind::Tuple(all) => all.iter().all(|x| self.only_given(*x, i)),
            TyKind::Adt(d, args) => args.iter().enumerate().all(|(k, a)| a.ty().is_none_or(|x| !self.types.any(x, &mut |k| matches!(k, TyKind::Param(j, _) if *j == i)) || self.covariant(*d, k) && self.only_given(x, i))),
            _ => !self.types.any(t, &mut |k| matches!(k, TyKind::Param(j, _) if *j == i)),
        }
    }

    /// Whether what the methods of a trait give of an associated type borrows from what `self` holds, and never from
    /// `self` itself, as `Option[Self.Item] in *self` says.
    fn comes_from_within(&self, of: DefId, name: &str) -> bool {
        self.def(of).members.iter().filter(|m| self.def(**m).kind == DefKind::Fn).all(|m| {
            let sig = self.sig(*m);
            if !self.types.any(sig.ty.ret, &mut |k| matches!(k, TyKind::Proj(r, n) if r.def == of && **n == *name)) {
                return true;
            }
            self.clauses(*m).ret.is_none_or(|c| {
                c.iter().all(|(i, behind)| {
                    let by_borrow = sig.ty.params.get(*i as usize).is_some_and(|p| matches!(&*self.types.kind(self.types.plain(*p)), TyKind::Ref(_) | TyKind::RefMut(_)));
                    *behind || !by_borrow
                })
            })
        })
    }

    /// Replaces associated types by what they are, where that is known.
    pub fn norm(&self, t: Ty, env: &[Pred]) -> Ty {
        if !self.types.any(t, &mut |k| matches!(k, TyKind::Proj(..) | TyKind::Static(_))) {
            return t;
        }
        // What borrows nothing is static without a word.
        if let TyKind::Static(e) = *self.types.kind(t) {
            let e = self.norm(e, env);
            return if self.borrows(e, env) { self.spread(e, env) } else { e };
        }
        if let TyKind::Proj(r, name) = &*self.types.kind(t) {
            let args = r.args.iter().map(|a| a.ty().map_or(a.clone(), |x| Arg::Ty(self.norm(x, env)))).collect();
            let r = TraitRef { def: r.def, args };
            if let Some(Proof::Impl(i, args)) = self.prove(&r, env)
                && let Some(&m) = self.def(i).members.iter().find(|m| *self.def(**m).name == **name && self.def(**m).kind == DefKind::AssocType) {
                    let value = self.norm(self.types.subst(self.assoc_value(m), &args), env);
                    // What comes out of something that borrows for ever does so too.
                    let lasts = matches!(&*self.types.kind(r.self_ty()), TyKind::Static(_)) && self.borrows(value, env) && self.comes_from_within(r.def, name);
                    return if lasts { self.spread(value, env) } else { value };
                }
            let said = env.iter().find_map(|p| if let Pred::Equal(x, n, t) = p { (*x == r && n == name).then_some(*t) } else { None });
            return said.unwrap_or_else(|| self.types.mk(TyKind::Proj(r, name.clone())));
        }
        self.types.map(t, &mut |x| self.norm(x, env), &mut Const::clone, &mut Effects::clone)
    }

    // ---- how things are written ----

    pub fn show(&self, t: Ty) -> String {
        use TyKind as T;
        let list = |ts: &[Ty]| ts.iter().map(|t| self.show(*t)).collect::<Vec<_>>().join(", ");
        match &*self.types.kind(t) {
            T::Error => "_".into(),
            T::Never => "never".into(),
            T::Bool => "bool".into(),
            T::Char => "char".into(),
            T::Int(i) => i.to_string(),
            T::Float(n) => format!("f{n}"),
            T::Str => "str".into(),
            T::Tuple(e) => format!("({})", list(e)),
            T::Array(e, n) => format!("[{}; {}]", self.show(*e), show_const(n)),
            T::Span(e) => format!("Span[{}]", self.show(*e)),
            T::SpanMut(e) => format!("SpanMut[{}]", self.show(*e)),
            T::Ref(e) => format!("&{}", self.show(*e)),
            T::RefMut(e) => format!("&mut {}", self.show(*e)),
            T::Ptr(e) => format!("Ptr[{}]", self.show(*e)),
            T::PtrMut(e) => format!("PtrMut[{}]", self.show(*e)),
            T::Static(e) => format!("static {}", self.show(*e)),
            T::Adt(d, args) => format!("{}{}", self.def(*d).name, self.show_args(*d, args)),
            T::Param(_, n) => n.to_string(),
            T::Proj(r, n) => format!("{}.{n}", self.show(r.self_ty())),
            T::Dyn(r) => {
                let (send, sync) = self.types.marked(r);
                format!("dyn {}{}{}{}", self.def(r.def).name, self.show_args(r.def, &r.args), if send { " + Send" } else { "" }, if sync { " + Sync" } else { "" })
            }
            T::Closure(..) => "a closure".into(),
            T::Fn(x) => format!("{}fn{}", if x.c { "extern \"c\" " } else { "" }, self.show_sig(x)),
            T::Callable(x) => format!("&fn{}", self.show_sig(x)),
        }
    }

    pub fn show_sig(&self, x: &FnTy) -> String {
        let params: Vec<String> = x.params.iter().map(|t| self.show(*t)).collect();
        let fails = x.fails.map_or(String::new(), |t| format!(" fails {}", self.show(t)));
        let effects = if x.effects == Effects::of(TRAP) { String::new() } else { format!(" effects {}", x.effects) };
        let ret = if x.ret == self.types.unit() { String::new() } else { format!(" -> {}", self.show(x.ret)) };
        format!("({}){fails}{effects}{ret}", params.join(", "))
    }

    fn show_args(&self, d: DefId, args: &[Arg]) -> String {
        let g = self.generics(d);
        // A default is not written, and neither is the type that implements a trait.
        let skip = (self.def(d).kind == DefKind::Trait) as usize;
        let global = self.lang("Global");
        let hidden = |a: &Arg| matches!(a, Arg::Ty(t) if matches!(&*self.types.kind(*t), TyKind::Adt(x, _) if Some(*x) == global)) || matches!(a, Arg::Effects(_));
        let shown: Vec<String> = args.iter().zip(&g.params).skip(skip).filter(|(a, _)| !hidden(a)).map(|(a, _)| match a {
            Arg::Ty(t) => self.show(*t),
            Arg::Const(c) => show_const(c),
            Arg::Effects(e) => e.to_string(),
        }).collect();
        if shown.is_empty() { String::new() } else { format!("[{}]", shown.join(", ")) }
    }

}

pub fn show_const(c: &Const) -> String {
    match c {
        Const::Value(v) => v.to_string(),
        Const::Param(_, n) => n.to_string(),
        Const::Error => "_".into(),
    }
}

/// The names of `a.b.c`, if there is nothing else in it.
// The translation to Opoka needs the lifetime's name.
#[allow(clippy::needless_lifetimes)]
fn names_of<'a>(n: &'a Node) -> Option<Vec<&'a str>> {
    let mut names = Vec::new();
    let mut at = n;
    while at.kind == K::Dot {
        names.push(at.text(f::DOT_MEMBER)?);
        at = at.node(f::DOT_BASE)?;
    }
    names.push(at.text(f::NAME_NAME).filter(|_| at.kind == K::Name)?);
    names.reverse();
    Some(names)
}

/// Whether [`Cx::const_expr`] can calculate an expression.
fn is_simple(n: &Node) -> bool {
    match n.kind {
        K::LitInt | K::Name => true,
        K::Binary => [f::BINARY_LHS, f::BINARY_RHS].iter().all(|x| n.node(*x).is_some_and(is_simple)),
        _ => false,
    }
}

/// An integer literal's value and suffix.
pub fn parse_int(lexeme: &str) -> Option<(u128, Option<Int>)> {
    if let Some(b) = byte_literal(lexeme) {
        return Some((b as u128, Some(Int::U(8))));
    }
    let split = lexeme.find(['i', 'u']);
    let (digits, suffix) = split.map_or((lexeme, None), |i| (&lexeme[..i], Int::parse(&lexeme[i..])));
    let digits: String = digits.chars().filter(|c| *c != '_').collect();
    let value = match digits.get(..2) {
        Some("0x") => u128::from_str_radix(&digits[2..], 16),
        Some("0o") => u128::from_str_radix(&digits[2..], 8),
        Some("0b") => u128::from_str_radix(&digits[2..], 2),
        _ => digits.parse(),
    };
    Some((value.ok()?, suffix))
}

fn parse_u64(lexeme: &str) -> Option<u64> {
    parse_int(lexeme).and_then(|(v, _)| u64::try_from(v).ok())
}

/// The value of a field that may be absent.
pub fn has(n: &Node, field: usize) -> bool {
    !matches!(n.get(field), Value::Absent)
}
