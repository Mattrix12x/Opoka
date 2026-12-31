//! A module: the functions that a program needs, its constants and statics, and its start.

use crate::function;
use opoka_interp::{Machine, Nowhere, Origin, Points};
use opoka_lir as lir;
use opoka_lir::{Address, Attributes, Builder, Callee, Compare, Data, DataId, End, Facts, Func, Function, Linkage, Param, Signature, Symbol, Type, Value, MOST_BYTES, PTR};
use opoka_mir::mir::{Instance, Mir};
use opoka_mir::{describe, Layouts, Shape};
use opoka_types::cx::DefKind;
use opoka_types::ty::{self, Arg, Const, DefId, Int, Ty, TyKind};
use opoka_types::Program;
use rustc_hash::FxHashMap as HashMap;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;

/// Why there is no module: what could not be translated, and where it is.
#[derive(Debug)]
pub struct Failed {
    pub message: String,
    pub place: String,
}

pub(crate) type Answer<T> = Result<T, Failed>;

/// A scalar in a value: where it is, and what it is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Leaf {
    pub at: u32,
    pub ty: Type,
    /// The numbers that it can be, if it is always there.
    pub range: Option<(u128, u128)>,
    /// It has a value whenever the whole has one. The bytes of another variant may never have been written.
    pub there: bool,
}

/// How a value travels between functions.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Class {
    /// It has no bytes.
    Empty,
    /// One or two scalars, as values.
    One(Leaf),
    Two(Leaf, Leaf),
    /// In memory, by its address: the size and the alignment.
    Memory(u64, u64),
}

impl Class {
    pub fn leaves(&self) -> impl Iterator<Item = Leaf> {
        let (a, b) = match self {
            Class::One(a) => (Some(*a), None),
            Class::Two(a, b) => (Some(*a), Some(*b)),
            _ => (None, None),
        };
        a.into_iter().chain(b)
    }
}

/// A value with more scalars than this is copied as bytes.
const FEW: usize = 8;

pub(crate) struct Unit<'p, 'a> {
    pub program: &'p Program<'a>,
    pub layouts: &'p Layouts<'p, 'a>,
    pub module: lir::Module,
    functions: HashMap<Instance, Func>,
    queue: VecDeque<(Instance, Func, Mir)>,
    /// The functions that C code defines or can call, by their names.
    names: HashMap<String, Func>,
    strings: HashMap<Vec<u8>, DataId>,
    tables: HashMap<(Ty, Ty), DataId>,
    statics: HashMap<DefId, DataId>,
    /// Data that is defined elsewhere, by its name for the linker.
    foreign_data: HashMap<String, DataId>,
    /// The names of functions that C code can call (ATT-6).
    exports: BTreeMap<DefId, String>,
    constants: HashMap<Instance, DataId>,
    leaves: RefCell<HashMap<Ty, Option<Rc<[Leaf]>>>>,
    /// Whether values of a type can hold addresses.
    /// The bytes of all data so far.
    bytes: u64,
    /// The file of each module that came up, by its number in the module.
    files: HashMap<usize, u32>,
    pub variables: bool,
    pub shown: HashMap<Ty, u32>,
    paths: BTreeMap<String, String>,
}

/// What a program does when the system starts it.
#[derive(Clone, Copy)]
pub enum Start<'s> {
    /// Nothing starts it: C code calls the functions that it exports.
    Exports,
    /// The same for a module of the library, with those of its names that are wanted. Its functions are not
    /// exported otherwise. They are weak: a program that is linked with them may have its own.
    Library(&'s str, &'s BTreeSet<String>),
    /// It runs this function, which has no parameters.
    Main(DefId),
    /// The machine starts it, without a system: this function never returns (ATT-8).
    Entry(DefId),
    /// It runs one of these tests: the one whose number is its first argument.
    Tests(&'s [DefId]),
}

/// What to translate.
pub struct Job<'j> {
    pub start: Start<'j>,
    /// The file of each module, for debuggers. Modules that are not here belong to the library.
    pub files: &'j BTreeMap<String, String>,
    /// Gets each graph before it is translated.
    pub graphs: Option<Reader<'j>>,
    /// Whether variables stay in memory, where a debugger can find them.
    pub variables: bool,
}

/// What gets to see graphs.
pub type Reader<'j> = &'j mut dyn FnMut(&Instance, &Mir);

/// Translates a program: what it starts with, and everything that this needs.
pub fn lower<'p, 'a>(program: &'p Program<'a>, layouts: &'p Layouts<'p, 'a>, mut job: Job) -> Result<lir::Module, Failed> {
    let mut unit = Unit {
        program,
        layouts,
        module: lir::Module { target: layouts.cx.build.target, features: layouts.cx.build.features.clone(), ..lir::Module::default() },
        functions: HashMap::default(),
        queue: VecDeque::new(),
        names: HashMap::default(),
        strings: HashMap::default(),
        tables: HashMap::default(),
        statics: HashMap::default(),
        foreign_data: HashMap::default(),
        exports: BTreeMap::new(),
        constants: HashMap::default(),
        leaves: RefCell::default(),
        bytes: 0,
        files: HashMap::default(),
        paths: job.files.clone(),
        variables: job.variables,
        shown: HashMap::default(),
    };
    unit.export(if let Start::Library(path, wanted) = job.start { Some((path, wanted)) } else { None })?;
    unit.placed()?;
    if !matches!(job.start, Start::Exports | Start::Library(..)) {
        unit.start(job.start)?;
    }
    while let Some((i, id, mir)) = unit.queue.pop_front() {
        if let Some(see) = &mut job.graphs {
            see(&i, &mir);
        }
        let mut f = function::define(&mut unit, &i, id, mir)?;
        lir::promote(&mut f);
        unit.module.functions[id.index()] = f;
    }
    if matches!(job.start, Start::Library(..)) {
        unit.module.functions.iter_mut().filter(|f| f.linkage == Linkage::Export).for_each(|f| f.linkage = Linkage::Weak);
    }
    lir::effects::infer(&mut unit.module);
    Ok(unit.module)
}

impl<'p, 'a> Unit<'p, 'a> {
    pub fn failed(&self, message: impl Into<String>) -> Failed {
        Failed { message: message.into(), place: String::new() }
    }
    /// What a type is, without `static`.
    pub fn kind(&self, t: Ty) -> Rc<TyKind> {
        let types = &self.layouts.cx.types;
        types.kind(types.plain(t))
    }
    pub fn layout(&self, t: Ty) -> Answer<Rc<opoka_mir::Layout>> {
        let l = self.layouts.of(t).map_err(|_| self.failed(format!("`{}` has no size that is known, or it is larger than memory", self.layouts.cx.show(t))))?;
        if l.size > MOST_BYTES {
            return Err(self.failed(format!("`{}` has {} bytes, and this compiler makes values of at most {MOST_BYTES}", self.layouts.cx.show(t), l.size)));
        }
        Ok(l)
    }

    // ---- what values consist of ----

    pub fn class(&self, t: Ty) -> Answer<Class> {
        let l = self.layout(t)?;
        if l.size == 0 {
            return Ok(Class::Empty);
        }
        Ok(match self.leaves(t)?.as_deref() {
            Some([a]) => Class::One(*a),
            // A number of 128 bits already takes two registers.
            Some([a, b]) if a.ty != Type::I128 && b.ty != Type::I128 => Class::Two(*a, *b),
            _ => Class::Memory(l.size, l.align),
        })
    }
    /// The scalars that a value consists of, in the order of their places, if they are few. Where
    /// variants keep different things in the same bytes, these are whole integers.
    pub fn leaves(&self, t: Ty) -> Answer<Option<Rc<[Leaf]>>> {
        if let Some(l) = self.leaves.borrow().get(&t) {
            return Ok(l.clone());
        }
        let mut list = Vec::new();
        let few = self.collect(t, 0, true, &mut list)?;
        let out = few.then(|| merged(list)).filter(|l| l.len() <= FEW).map(Rc::from);
        self.leaves.borrow_mut().insert(t, out.clone());
        Ok(out)
    }
    /// What a lane of a vector with these numbers is, and its size.
    fn lane(&self, t: Ty) -> Option<(lir::Lane, u64)> {
        Some(match &*self.kind(self.layouts.cx.types.plain(t)) {
            TyKind::Float(32) => (lir::Lane::F32, 4),
            TyKind::Float(_) => (lir::Lane::F64, 8),
            TyKind::Int(i) => match i.size() {
                1 => (lir::Lane::I8, 1),
                2 => (lir::Lane::I16, 2),
                4 => (lir::Lane::I32, 4),
                8 => (lir::Lane::I64, 8),
                _ => return None,
            },
            _ => return None,
        })
    }
    /// Adds the scalars of a value at an offset. `sure` says that they are there whenever the value is.
    /// Returns `false` if there are too many.
    fn collect(&self, t: Ty, at: u64, sure: bool, out: &mut Vec<Leaf>) -> Answer<bool> {
        let l = self.layout(t)?;
        if l.size == 0 {
            return Ok(true);
        }
        if out.len() > 8 * FEW || at > i32::MAX as u64 {
            return Ok(false);
        }
        let t = self.layouts.cx.types.plain(t);
        let kind = self.kind(t);
        let leaf = |at: u64, ty: Type, range: Option<(u128, u128)>| Leaf { at: at as u32, ty, range: range.filter(|_| sure), there: sure };
        let whole = |bytes: u64| Type::int(bytes).expect("the size of an integer");
        let parts = |out: &mut Vec<Leaf>, variant: u32, offsets: &[u64], sure: bool| -> Answer<bool> {
            let types = self.layouts.part_types(t, variant).expect("it has parts");
            for (o, e) in offsets.iter().zip(types) {
                if !self.collect(e, at + o, sure, out)? {
                    return Ok(false);
                }
            }
            Ok(true)
        };
        // A vector is copied as what it is, so that LLVM sees its lanes. Code for a kernel leaves vectors alone.
        if let TyKind::Adt(d, args) = &*kind
            && !self.module.target.kernel
            && let Some((lane, size)) = match args.first() {
                Some(Arg::Ty(e)) if self.layouts.cx.is_lang(*d, "Simd") => self.lane(*e),
                _ if self.layouts.cx.is_lang(*d, "SimdMask") => Some((lir::Lane::I8, 1)),
                _ => None,
            }
        {
            let (each, mut k) = (16 / size, 0);
            while l.size - k >= 16 {
                out.push(leaf(at + k, Type::Vector(lane, each as u8), None));
                k += 16;
            }
            while k < l.size {
                out.push(leaf(at + k, lane.of(), None));
                k += size;
            }
            return Ok(true);
        }
        match &l.shape {
            Shape::Scalar => {
                let (ty, range) = match &*kind {
                    TyKind::Float(32) => (Type::F32, None),
                    TyKind::Float(_) => (Type::F64, None),
                    TyKind::Bool => (Type::I8, Some((0, 1))),
                    TyKind::Char => (Type::I32, Some((0, 0x10ffff))),
                    // A number with a sign that does not fill its bytes can be at both ends.
                    TyKind::Int(i) => (whole(l.size), (!i.signed() && (i.bits() as u64) < 8 * l.size).then(|| (0, i.max()))),
                    _ => (PTR, None),
                };
                out.push(leaf(at, ty, range));
            }
            Shape::Pair => {
                let second = match &*kind {
                    TyKind::Str | TyKind::Span(_) | TyKind::SpanMut(_) => Type::I64,
                    _ => PTR,
                };
                out.extend([leaf(at, PTR, None), leaf(at + 8, second, None)]);
            }
            Shape::Bits(_) => out.push(leaf(at, whole(l.size), None)),
            Shape::Array { stride, count } => {
                let TyKind::Array(e, _) = &*kind else { unreachable!("only an array has this shape") };
                for i in 0..*count {
                    if !self.collect(*e, at + i * stride, sure, out)? {
                        return Ok(false);
                    }
                }
            }
            Shape::Parts(offsets) => {
                let union = matches!(&*kind, TyKind::Adt(d, _) if self.layouts.cx.def(*d).kind == DefKind::Union);
                return parts(out, 0, offsets, sure && !union);
            }
            Shape::Tagged { tag, tags, variants } => {
                for (v, offsets) in variants.iter().enumerate() {
                    if !parts(out, v as u32, offsets, false)? {
                        return Ok(false);
                    }
                }
                let range = tags.iter().min().copied().zip(tags.iter().max().copied());
                out.push(leaf(at, whole(*tag), range));
            }
            Shape::Nullable { payload, parts: offsets, pointer } => {
                let before = out.len();
                if !parts(out, *payload, offsets, false)? {
                    return Ok(false);
                }
                // The pointer also says which variant it is.
                out[before..].iter_mut().filter(|l| l.at as u64 == at + pointer).for_each(|l| l.there = sure);
            }
        }
        Ok(true)
    }

    // ---- signatures ----

    /// The signature of a function: where the result goes if it does not travel in registers, where
    /// the error goes, and the parameters. A function that can fail returns whether it did.
    pub fn signature(&self, params: &[Ty], ret: Ty, fails: Option<Ty>) -> Answer<Signature> {
        let mut s = Signature::own();
        let class = self.class(ret)?;
        let by_address = by_address(class, fails.is_some());
        if by_address {
            s.params.push(self.hidden(ret)?);
        }
        if let Some(e) = fails {
            if self.class(e)? != Class::Empty {
                s.params.push(self.hidden(e)?);
            }
            s.results.push(Param { ty: Type::I8, facts: Facts { range: Some((0, 1)), ..Facts::default() } });
        }
        if !by_address {
            // After a failure, the value is no value of the type.
            s.results.extend(class.leaves().map(|l| Param { ty: l.ty, facts: if fails.is_some() { Facts::default() } else { self.facts(ret, l, false) } }));
        }
        for t in params {
            match self.class(*t)? {
                Class::Memory(..) => s.params.push(self.hidden(*t)?),
                c => s.params.extend(c.leaves().map(|l| Param { ty: l.ty, facts: self.facts(*t, l, true) })),
            }
        }
        Ok(s)
    }
    /// A pointer to memory for a value, which belongs to the callee until it returns.
    fn hidden(&self, t: Ty) -> Answer<Param> {
        let l = self.layout(t)?;
        Ok(Param { ty: PTR, facts: Facts { no_alias: true, non_null: true, bytes: l.size, align: l.align as u32, ..Facts::default() } })
    }
    /// What a type says about a scalar of its values (UNS-5, UNS-6).
    fn facts(&self, t: Ty, l: Leaf, given: bool) -> Facts {
        let mut f = Facts { range: l.range, ..Facts::default() };
        let mut target = |e: Ty, exclusive: bool, one: bool| {
            let changes = self.layouts.changes_when_shared(e);
            // A device changes its memory by itself, and sees every access.
            let device = self.layouts.is_of_device(e);
            f.non_null = true;
            f.align = self.layouts.of(e).map_or(0, |l| if l.align > 1 { l.align as u32 } else { 0 });
            // What a lock or a counter guards can go away while the borrow is still there.
            if one && !changes {
                f.bytes = self.layouts.of(e).map_or(0, |l| l.size);
            }
            f.no_alias = given && !device && (exclusive || !changes);
            f.read_only = given && !exclusive && !changes;
        };
        match &*self.kind(t) {
            TyKind::Ref(e) if l.at == 0 => target(*e, false, true),
            TyKind::RefMut(e) if l.at == 0 => target(*e, true, true),
            TyKind::Span(e) if l.at == 0 => target(*e, false, false),
            TyKind::SpanMut(e) if l.at == 0 => target(*e, true, false),
            TyKind::Str if l.at == 0 => target(self.layouts.cx.types.int(Int::U(8)), false, false),
            // The table of a trait object or the code of a closure.
            TyKind::Ref(_) | TyKind::RefMut(_) | TyKind::Callable(_) | TyKind::Fn(_) => f.non_null = true,
            _ => {}
        }
        f
    }

    /// The signature of a function by its graph. One that is declared `extern "c"` is called as C calls
    /// functions, by everyone.
    fn signature_of(&self, i: &Instance, mir: &Mir) -> Answer<Signature> {
        if self.is_c(i) {
            let Instance::Fn(d, _) = i else { unreachable!("only a declared function is") };
            return Ok(self.plan(&self.layouts.cx.sig(*d).ty)?.signature);
        }
        let params: Vec<Ty> = mir.locals[1..=mir.params].iter().map(|l| l.ty).collect();
        self.signature(&params, mir.locals[0].ty, mir.error.map(|e| mir.locals[e as usize].ty))
    }
    pub fn is_c(&self, i: &Instance) -> bool {
        matches!(i, Instance::Fn(d, _) if self.layouts.cx.sig(*d).ty.c) || self.is_handler(i)
    }
    /// How a function in an `extern "c"` block is declared.
    pub fn declaration(&self, d: DefId) -> Answer<Signature> {
        let sig = self.layouts.cx.sig(d);
        let mut s = self.plan(&sig.ty)?.signature;
        s.named = sig.variadic.then_some(s.params.len() as u32);
        Ok(s)
    }

    // ---- functions ----

    fn declare(&mut self, f: Function) -> Func {
        self.module.functions.push(f);
        Func(self.module.functions.len() as u32 - 1)
    }
    /// A function by its instance. Its body is translated later.
    pub fn function(&mut self, i: &Instance) -> Answer<Func> {
        if let Some(f) = self.functions.get(i) {
            return Ok(*f);
        }
        if let Instance::Fn(d, _) = i
            && self.layouts.cx.def(*d).parent.is_some_and(|p| self.layouts.cx.def(p).kind == DefKind::Extern) {
                let s = self.declaration(*d)?;
                return Ok(self.foreign(&self.foreign_name(*d), &s).0);
            }
        let mir = opoka_mir::ready(self.program, self.layouts, i).map_err(|u| Failed { message: u.message, place: describe(self.layouts.cx, u.pos) })?;
        let signature = self.signature_of(i, &mir)?;
        let exported = if let Instance::Fn(d, _) = i { self.exports.get(d).cloned() } else { None };
        let attributes = Attributes { never_returns: mir.error.is_none() && matches!(&*self.kind(mir.locals[0].ty), TyKind::Never), ..self.attributes(i) };
        let place = self.source(i).map(|(m, at)| (self.file(m), self.layouts.cx.position(m, at).0));
        let (name, linkage) = match &exported {
            Some(name) => (name.clone(), Linkage::Export),
            None => (format!("{}.{}", plain(&mir.name), self.module.functions.len()), Linkage::Local),
        };
        let id = self.declare(Function { name, shown: mir.name.clone(), linkage, signature, attributes, place, ..Function::default() });
        if let Some(name) = exported {
            self.names.insert(name, id);
        }
        // What the processor calls stands in front of the function itself, and is what assembly names.
        let front = if self.is_handler(i) { self.handler(id, mir.params)? } else { id };
        self.functions.insert(i.clone(), front);
        self.queue.push_back((i.clone(), id, mir));
        Ok(front)
    }
    fn is_handler(&self, i: &Instance) -> bool {
        matches!(i, Instance::Fn(d, _) if self.layouts.cx.attribute(*d, "interrupt").is_some())
    }
    /// The code around a handler of interrupts. It saves the registers that the handler may change, gives
    /// it those of the interrupted code if it takes them, and goes back there.
    fn handler(&mut self, to: Func, params: usize) -> Answer<Func> {
        let (f, m) = (&self.module.functions[to.index()], &self.module);
        let asm = opoka_asm::handler(m.target, &m.features, params);
        let place = f.place;
        let (name, shown) = (format!("{}.interrupt", f.name), format!("{}, as the processor calls it", f.shown));
        self.assembly(Function { name, shown, place, ..Function::default() }, asm, vec![Symbol::Func(to)])
    }
    /// Makes a function that is its assembly alone. `{0}` in it is the first symbol, and so on.
    fn assembly(&mut self, f: Function, template: String, symbols: Vec<Symbol>) -> Answer<Func> {
        let attributes = Attributes { naked: true, never_returns: true, ..f.attributes.clone() };
        let mut b = Builder::new(Function { signature: Signature { c: true, ..Signature::default() }, attributes, ..f });
        let operands = symbols.into_iter().map(|s| lir::AsmOperand { register: lir::Register::Symbol(s), input: None, output: None, late: false }).collect();
        let options = lir::AsmOptions { no_return: true, ..lir::AsmOptions::default() };
        b.push(lir::Op::Asm(Box::new(lir::Asm { template, operands, options })), &[]);
        b.end(End::Unreachable);
        Ok(self.declare(b.f))
    }
    /// The module and the offset of what declares a function.
    pub fn source(&self, i: &Instance) -> Option<(usize, u32)> {
        let cx = self.layouts.cx;
        match i {
            Instance::Fn(d, _) => Some((cx.def(*d).module, cx.def(*d).node.span.start)),
            Instance::Closure(c, _) => {
                let c = &cx.closures.borrow()[*c as usize];
                c.body.as_ref().map(|b| (c.module, b.block.span.start))
            }
            _ => None,
        }
    }
    fn file(&mut self, module: usize) -> u32 {
        if let Some(n) = self.files.get(&module) {
            return *n;
        }
        let path = self.layouts.cx.modules[module].path;
        let file = self.paths.get(path).cloned().unwrap_or_else(|| format!("stdlib/{}.op", path.replacen('.', "/src/", 1).replace('.', "/")));
        let n = self.module.files.len() as u32;
        self.module.files.push(file);
        self.files.insert(module, n);
        n
    }
    /// What the declaration of a function says about it.
    fn attributes(&self, i: &Instance) -> Attributes {
        let cx = self.layouts.cx;
        let mut out = Attributes::default();
        if let Instance::Fn(d, _) = i {
            use opoka_tree::field as f;
            for a in cx.def(*d).node.list(0) {
                match a.text(f::ATTR_NAME) {
                    Some("cold") => out.cold = true,
                    Some("inline") => out.inline = a.list(f::ATTR_ARGS).first().map(|w| w.text(f::ATTR_WORD_NAME) == Some("always")),
                    Some("naked") => out.naked = true,
                    _ => {}
                }
            }
            out.section = attribute(cx.def(*d).node, "section");
            out.align = Some(self.layouts.alignment(*d) as u32).filter(|n| *n > 1).unwrap_or(0);
        }
        // A closure runs where the function around it has run.
        out.features = match i {
            Instance::Fn(d, _) => cx.features(*d),
            Instance::Closure(c, _) => cx.features(cx.closures.borrow()[*c as usize].owner),
            _ => Default::default(),
        };
        out
    }

    /// A function that is defined elsewhere, or that this program exports, by its C name. `false` says
    /// that it has been declared with other types.
    pub fn foreign(&mut self, name: &str, s: &Signature) -> (Func, bool) {
        if let Some(&f) = self.names.get(name) {
            let known = &mut self.module.functions[f.index()].signature;
            // Two declarations of one function may say different things about its effects.
            known.may |= s.may;
            return (f, s.fits(known));
        }
        let id = self.declare(Function { name: name.into(), linkage: Linkage::Import, signature: s.clone(), ..Function::default() });
        self.names.insert(name.into(), id);
        (id, true)
    }
    /// The symbol of something in an `extern "c"` block.
    pub fn foreign_name(&self, d: DefId) -> String {
        let def = self.layouts.cx.def(d);
        attribute(def.node, "link_name").unwrap_or(def.name.to_string())
    }
    /// Makes the functions and statics that C code can use: those of the program, or of one module of the library.
    fn export(&mut self, only: Option<(&str, &BTreeSet<String>)>) -> Answer<()> {
        let cx = self.layouts.cx;
        let chosen = |d: DefId| {
            let m = &cx.modules[cx.def(d).module];
            only.map_or(!m.library, |(path, _)| m.path == path)
        };
        for d in cx.all().filter(|d| matches!(cx.def(*d).kind, DefKind::Fn | DefKind::Static) && chosen(*d)) {
            if let Some(name) = attribute(cx.def(d).node, "export").filter(|n| only.is_none_or(|(_, wanted)| wanted.contains(n))) {
                if let Some((other, _)) = self.exports.iter().find(|x| *x.1 == name) {
                    return Err(self.failed(format!("`{}` and `{}` are both exported as `{name}` (ATT-6)", cx.path(*other), cx.path(d))));
                }
                self.exports.insert(d, name);
            }
        }
        // Statics can have pointers to functions, which have their names then.
        let (statics, functions): (Vec<DefId>, Vec<DefId>) = self.exports.keys().partition(|d| cx.def(**d).kind == DefKind::Static);
        for d in functions {
            self.function(&Instance::Fn(d, Vec::new()))?;
        }
        for d in statics {
            self.static_data(d)?;
        }
        Ok(())
    }

    /// Makes what has a section of its own, whether or not something refers to it (ATT-9).
    fn placed(&mut self) -> Answer<()> {
        for d in self.layouts.cx.marked("section") {
            match self.layouts.cx.def(d).kind {
                DefKind::Fn => self.function(&Instance::Fn(d, Vec::new())).map(|_| ())?,
                _ => self.static_data(d).map(|_| ())?,
            }
        }
        Ok(())
    }

    // ---- data ----

    fn data(&mut self, kind: &str, image: Image, align: u64, writable: bool) -> DataId {
        let Image { bytes, mut addresses } = image;
        self.bytes += bytes.len() as u64;
        addresses.sort_by_key(|a| a.0);
        let name = format!("{kind}.{}", self.module.data.len());
        self.module.data.push(Data { name, linkage: Linkage::Local, writable, align: align as u32, bytes, addresses, section: None });
        DataId(self.module.data.len() as u32 - 1)
    }
    pub fn string(&mut self, bytes: &[u8]) -> DataId {
        if let Some(&d) = self.strings.get(bytes) {
            return d;
        }
        let id = self.data("text", Image { bytes: bytes.to_vec(), addresses: Vec::new() }, 1, false);
        self.strings.insert(bytes.to_vec(), id);
        id
    }

    /// The table of a trait object: what destroys the value or null, its size, its alignment and its
    /// methods.
    pub fn table(&mut self, me: Ty, object: Ty) -> Answer<DataId> {
        if let Some(&d) = self.tables.get(&(me, object)) {
            return Ok(d);
        }
        let l = self.layout(me)?;
        let (drop, methods) = opoka_mir::table(self.layouts, me, object);
        let mut image = Image { bytes: vec![0; 24 + 8 * methods.len()], addresses: Vec::new() };
        image.bytes[8..16].copy_from_slice(&l.size.to_le_bytes());
        image.bytes[16..24].copy_from_slice(&l.align.to_le_bytes());
        for (at, i) in drop.iter().map(|d| (0, d)).chain(methods.iter().enumerate().map(|(k, m)| (24 + 8 * k as u32, m))) {
            image.addresses.push((at, Symbol::Func(self.function(i)?)));
        }
        let id = self.data("table", image, 8, false);
        self.tables.insert((me, object), id);
        Ok(id)
    }

    pub fn static_data(&mut self, d: DefId) -> Answer<DataId> {
        if let Some(&id) = self.statics.get(&d) {
            return Ok(id);
        }
        let cx = self.layouts.cx;
        let ty = cx.const_type(d);
        let align = self.layouts.alignment(d);
        let id = if cx.def(d).parent.is_some_and(|p| cx.def(p).kind == DefKind::Extern) {
            let align = self.layout(ty)?.align.max(align) as u32;
            let name = self.foreign_name(d);
            match self.exports.iter().find(|x| *x.1 == name && cx.def(*x.0).kind == DefKind::Static).map(|x| *x.0) {
                Some(own) => self.static_data(own)?,
                None => self.elsewhere(&name, align),
            }
        } else {
            let changes = cx.def(d).node.flag(opoka_tree::field::STATIC_MUTABLE) || self.layouts.changes_when_shared(ty);
            let kind = format!("{}.static", plain(&cx.path(d)));
            let id = self.value(&Instance::Value(d, Vec::new()), ty, &kind, changes, align)?;
            let data = &mut self.module.data[id.index()];
            data.section = attribute(cx.def(d).node, "section");
            if let Some(name) = self.exports.get(&d) {
                (data.name, data.linkage) = (name.clone(), Linkage::Export);
            }
            id
        };
        self.statics.insert(d, id);
        Ok(id)
    }
    /// Data that something else defines. Two declarations of the same name mean the same data.
    fn elsewhere(&mut self, name: &str, align: u32) -> DataId {
        if let Some(&id) = self.foreign_data.get(name) {
            // What both say is right.
            let known = &mut self.module.data[id.index()].align;
            *known = align.max(*known);
            return id;
        }
        self.module.data.push(Data { name: name.into(), linkage: Linkage::Import, writable: true, align, ..Data::default() });
        let id = DataId(self.module.data.len() as u32 - 1);
        self.foreign_data.insert(name.into(), id);
        id
    }
    pub fn constant(&mut self, i: &Instance, ty: Ty) -> Answer<DataId> {
        if let Some(&id) = self.constants.get(i) {
            return Ok(id);
        }
        let id = self.value(i, ty, "const", false, 1)?;
        self.constants.insert(i.clone(), id);
        Ok(id)
    }
    /// Calculates a value now (CMP-1) and stores it in the module.
    fn value(&mut self, i: &Instance, ty: Ty, kind: &str, writable: bool, align: u64) -> Answer<DataId> {
        let mut host = Nowhere;
        let (program, layouts) = (self.program, self.layouts);
        let mut m = Machine::new(program, layouts, &mut host);
        m.fuel = program.cx.build.packages.values().filter_map(|p| p.fuel).fold(opoka_interp::COMPILE_TIME_FUEL, u64::max);
        let place = opoka_mir::name_of(program, i);
        let at = m.evaluate(i).map_err(|s| Failed { message: format!("this value cannot be calculated: {}", opoka_interp::explain(&s)), place })?.0;
        self.copied(&m, at, ty, kind, writable, align)
    }
    /// Copies a value out of the interpreter's memory, with everything that it points to.
    fn copied(&mut self, m: &Machine, at: u64, ty: Ty, kind: &str, writable: bool, align: u64) -> Answer<DataId> {
        let l = self.layout(ty)?;
        if self.bytes + l.size > MOST_BYTES {
            return Err(self.failed(format!("all constants and statics together have more than {MOST_BYTES} bytes, which this compiler does not take")));
        }
        let bytes = m.memory().raw(at, l.size).map_err(|w| self.failed(w.0))?.to_vec();
        let mut image = Image { bytes, addresses: Vec::new() };
        self.pointers(m, at, ty, &mut image)?;
        Ok(self.data(kind, image, l.align.max(align), writable))
    }
    /// Puts what the linker has to write in place of the interpreter's addresses.
    fn pointers(&mut self, m: &Machine, at: u64, ty: Ty, image: &mut Image) -> Answer<()> {
        let bytes = self.layouts.cx.types.int(Int::U(8));
        for (offset, (a, points)) in m.addresses(at, ty).map_err(|w| self.failed(w.0))? {
            let gone = "a constant points to something that only exists while it is calculated";
            let to = match (m.origin(a), points) {
                (_, Points::Running) => return Err(self.failed("a constant holds something that only a running program has")),
                (Origin::Number, Points::Anywhere) => continue,
                (Origin::Function(i), _) => Symbol::Func(self.function(&i)?),
                (Origin::Static(d, k), _) => Symbol::Data(self.static_data(d)?, k as i32),
                // A view of nothing is aligned too.
                (_, Points::Many(e, 0)) => match self.layout(e)?.align {
                    1 => Symbol::Data(self.string(&[]), 0),
                    align => Symbol::Data(self.data("const", Image { bytes: Vec::new(), addresses: Vec::new() }, align, false), 0),
                },
                (Origin::Literal(all, k), Points::Many(e, n)) if e == bytes && (k, n) == (0, all.len() as u64) => Symbol::Data(self.string(&all), 0),
                (Origin::Literal(all, k), Points::Anywhere) => Symbol::Data(self.string(&all), k as i32),
                (_, Points::To(e)) => Symbol::Data(self.copied(m, a, e, "const", false, 1)?, 0),
                (_, Points::Many(e, n)) => {
                    let all = self.layouts.cx.types.mk(TyKind::Array(e, Const::Value(n)));
                    Symbol::Data(self.copied(m, a, all, "const", false, 1)?, 0)
                }
                (Origin::Passing, Points::Anywhere) => return Err(self.failed(gone)),
            };
            image.point(offset, to);
        }
        Ok(())
    }

    // ---- the start ----

    /// `main` as the system calls it: it runs the program's `main` or a test, and reports a failure
    /// (ERR-14).
    fn start(&mut self, start: Start) -> Answer<()> {
        if let Start::Entry(d) = start {
            return self.entry(d);
        }
        if self.names.contains_key("main") {
            return Err(self.failed("the program has a start of its own and exports a function as `main` (ATT-6)"));
        }
        let signature = Signature { c: true, params: vec![Param::new(Type::I32), Param::new(PTR)], results: vec![Param::new(Type::I32)], ..Signature::default() };
        let declared = Function { name: "main".into(), linkage: Linkage::Export, signature, ..Function::default() };
        let id = self.declare(declared.clone());
        self.names.insert("main".into(), id);
        let mut b = Builder::new(declared);
        let given = b.params(b.at).to_vec();
        match start {
            Start::Exports | Start::Library(..) | Start::Entry(_) => unreachable!("the system does not start it"),
            Start::Main(d) => self.run(&mut b, d, &given)?,
            Start::Tests(tests) => {
                let s = Signature { c: true, params: vec![Param::new(PTR)], named: None, results: vec![Param::new(Type::I32)], may: lir::Effects::NONE };
                let (number, _) = self.foreign("atoi", &s);
                let argv = b.params(b.at)[1];
                let argument = b.load(PTR, Address::from(argv).plus(8), lir::Access { written: true, ..lir::Access::aligned(8) });
                let number = b.call(Callee::Known(number), vec![argument], &[Type::I32])[0];
                let cases: Vec<_> = tests.iter().map(|_| b.block()).collect();
                let none = b.block();
                b.end(End::Switch(number, cases.iter().enumerate().map(|(i, c)| (i as u128, (*c).into())).collect(), none.into()));
                b.switch_to(none);
                let status = b.int(Type::I32, 2);
                b.end(End::Return(vec![status]));
                for (d, block) in tests.iter().zip(cases) {
                    b.switch_to(block);
                    self.run(&mut b, *d, &given)?;
                }
            }
        }
        lir::promote(&mut b.f);
        self.module.functions[id.index()] = b.f;
        Ok(())
    }
    /// The first instructions of a program without a system. A program that exports `_start` has its own.
    fn entry(&mut self, d: DefId) -> Answer<()> {
        let to = self.function(&Instance::Fn(d, Vec::new()))?;
        if self.exports.values().any(|name| name == "_start") {
            return Ok(());
        }
        // The host has already made the stack and filled the memory. It ends the program: `to` never returns.
        if self.module.target.is_guest() {
            let f = Function { name: "_start".into(), linkage: Linkage::Export, signature: Signature { c: true, may: lir::Effects::ALL, ..Signature::default() }, ..Function::default() };
            let id = self.declare(f.clone());
            let mut b = Builder::new(f);
            b.call(Callee::Known(to), Vec::new(), &[]);
            b.end(End::Unreachable);
            self.module.functions[id.index()] = b.f;
            return Ok(());
        }
        // The linker script says where these are.
        let bounds: Vec<Symbol> = ["__stack_top", "__bss_start", "__bss_end"].iter().map(|name| Symbol::Data(self.elsewhere(name, 16), 0)).collect();
        let asm = opoka_asm::start(self.module.target, &self.module.features);
        let attributes = Attributes { section: Some(".start.text".into()), ..Attributes::default() };
        let f = Function { name: "_start".into(), linkage: Linkage::Export, attributes, ..Function::default() };
        let id = self.assembly(f, asm, std::iter::once(Symbol::Func(to)).chain(bounds).collect())?;
        if let Some(known) = self.names.insert("_start".into(), id) {
            // The program has mentioned it already.
            let made = self.module.functions.pop().expect("it is the last one");
            self.module.functions[known.index()] = made;
            self.names.insert("_start".into(), known);
        }
        Ok(())
    }
    /// Calls a function without parameters and returns the status of the program: 1 if it failed.
    fn run(&mut self, b: &mut Builder, d: DefId, given: &[lir::Value]) -> Answer<()> {
        // Only a program that can ask for its arguments keeps them.
        if self.layouts.cx.absolute(&["std", "env", "args"]).is_some() {
            let keep = self.function(&self.library("std.sys.keep_arguments", Vec::new()))?;
            b.call(Callee::Known(keep), given.to_vec(), &[]);
        }
        let user = self.function(&Instance::Fn(d, Vec::new()))?;
        let fails = self.layouts.cx.sig(d).ty.fails;
        let results: Vec<Type> = self.module.functions[user.index()].signature.results.iter().map(|r| r.ty).collect();
        let give = |b: &mut Builder, status: u128| {
            let status = b.int(Type::I32, status);
            b.end(End::Return(vec![status]));
        };
        let Some(e) = fails else {
            b.call(Callee::Known(user), Vec::new(), &results);
            give(b, 0);
            return Ok(());
        };
        let report = self.function(&self.library("std.rt.report_failure", vec![Arg::Ty(e)]))?;
        let l = self.layout(e)?;
        let at = if l.size == 0 {
            b.int(PTR, l.align as u128)
        } else {
            let slot = b.slot(l.size, l.align);
            b.address(slot)
        };
        let args = if l.size == 0 { vec![] } else { vec![at] };
        let failed = b.call(Callee::Known(user), args, &results)[0];
        let (bad, good) = (b.cold_block(), b.block());
        b.branch(failed, bad, good, Some(false));
        b.switch_to(bad);
        b.call(Callee::Known(report), vec![at], &[]);
        give(b, 1);
        b.switch_to(good);
        give(b, 0);
        Ok(())
    }

    pub fn library(&self, path: &str, args: Vec<Arg>) -> Instance {
        let parts: Vec<&str> = path.split('.').collect();
        match self.layouts.cx.absolute(&parts) {
            Some((opoka_types::cx::Res::Def(d), _)) => Instance::Fn(d, args),
            _ => panic!("the library has no `{path}`"),
        }
    }
}

/// Bytes, and the addresses in them.
struct Image {
    bytes: Vec<u8>,
    addresses: Vec<(u32, Symbol)>,
}

impl Image {
    /// Puts an address in place of the one that the interpreter has there.
    fn point(&mut self, at: u64, to: Symbol) {
        self.bytes[at as usize..at as usize + 8].fill(0);
        self.addresses.push((at as u32, to));
    }
}

/// The effects in the type of a function. If it has effects that its user chooses, it may do anything.
pub(crate) fn declared(e: &ty::Effects) -> lir::Effects {
    let has = |bit: u8| !e.params.is_empty() || !e.of.is_empty() || e.known & bit != 0;
    lir::Effects { alloc: has(ty::ALLOC), block: has(ty::BLOCK), io: has(ty::IO), suspend: has(ty::SUSPEND), trap: has(ty::TRAP) }
}

/// Whether a result goes to memory that the caller gives. Whether a function failed takes one of the
/// two registers for results.
pub(crate) fn by_address(ret: Class, fails: bool) -> bool {
    match ret {
        Class::Empty => false,
        Class::One(l) => fails && l.ty == Type::I128,
        Class::Two(..) => fails,
        Class::Memory(..) => true,
    }
}

/// Scalars in order, each once. Those that overlap become integers that cover them.
fn merged(mut list: Vec<Leaf>) -> Vec<Leaf> {
    list.sort_by_key(|l| (l.at, l.ty.size()));
    let mut out = Vec::new();
    let mut i = 0;
    while i < list.len() {
        let first = list[i];
        let mut end = first.at + first.ty.size();
        let mut k = i + 1;
        while k < list.len() && list[k].at < end {
            end = end.max(list[k].at + list[k].ty.size());
            k += 1;
        }
        let together = &list[i..k];
        i = k;
        let same = |f: &dyn Fn(&Leaf) -> bool| together.iter().all(f);
        if same(&|x| *x == first) {
            out.push(first);
        } else if same(&|x| x.at == first.at && x.ty.size() == first.ty.size()) {
            let ty = if same(&|x| x.ty == first.ty) {
                first.ty
            } else if together.iter().any(|x| x.ty.is_ptr()) {
                PTR
            } else {
                Type::int(first.ty.size() as u64).expect("the size of a scalar")
            };
            out.push(Leaf { at: first.at, ty, range: None, there: false });
        } else {
            let mut at = first.at;
            while at < end {
                let size = [8, 4, 2, 1].into_iter().find(|s| at.is_multiple_of(*s) && at + s <= end).expect("one byte always fits");
                out.push(Leaf { at, ty: Type::int(size as u64).expect("the size of an integer"), range: None, there: false });
                at += size;
            }
        }
    }
    out
}

/// A name with only the characters that every linker and debugger takes.
fn plain(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '.' { c } else { '_' }).take(80).collect()
}

/// The text in an attribute such as `@export("name")`.
fn attribute(n: &opoka_tree::Node, name: &str) -> Option<String> {
    use opoka_tree::field as f;
    let a = n.list(0).iter().find(|a| a.text(f::ATTR_NAME) == Some(name))?;
    Some(a.list(f::ATTR_ARGS).first()?.text(f::ATTR_STR_VALUE)?.trim_matches('"').to_string())
}

/// The comparison that an operator makes of integers with or without a sign.
pub(crate) fn comparison(op: opoka_mir::mir::BinOp, signed: bool) -> Option<Compare> {
    use opoka_mir::mir::BinOp as B;
    Some(match (op, signed) {
        (B::Eq, _) => Compare::Equal,
        (B::Ne, _) => Compare::NotEqual,
        (B::Lt, true) => Compare::LessSigned,
        (B::Le, true) => Compare::LessEqualSigned,
        (B::Gt, true) => Compare::GreaterSigned,
        (B::Ge, true) => Compare::GreaterEqualSigned,
        (B::Lt, false) => Compare::LessUnsigned,
        (B::Le, false) => Compare::LessEqualUnsigned,
        (B::Gt, false) => Compare::GreaterUnsigned,
        (B::Ge, false) => Compare::GreaterEqualUnsigned,
        _ => return None,
    })
}

/// The address that something without bytes has.
pub(crate) fn nowhere(b: &mut Builder, align: u64) -> Value {
    b.int(PTR, align as u128)
}
