//! E4: how the borrows in real systems code would be written in Opoka (docs/RESEARCH.md §8, H3).
//!
//! Reads the function signatures and type definitions of Rust crates and sorts those with a borrow
//! by what a caller has to know about it. Bodies are not read: a signature is where Rust and Opoka
//! both state what depends on what. Code that macros produce and code for tests is not counted.
//!
//! usage: e4-ownership CRATE_DIRECTORY...

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use syn::*;

/// The classes, from the simplest to the hardest. A signature counts once, under its hardest.
const CLASSES: [&str; 13] = [
    "fn: borrows only in parameters",
    "fn: stores one argument in another",
    "fn: result borrows from an argument",
    "fn: result borrows what `&self` borrows",
    "fn: result borrows what `&mut self` borrows",
    "fn: the same, in an iterator",
    "fn: closure that returns a borrow",
    "fn: borrow in heap memory",
    "fn: result borrows from no argument",
    "type: one lifetime",
    "type: several lifetimes",
    "type: borrow in heap memory",
    "trait: lifetime parameter",
];
const HEAP: [&str; 12] = ["Vec", "Box", "Rc", "Arc", "HashMap", "BTreeMap", "HashSet", "BTreeSet", "VecDeque", "BinaryHeap", "LinkedList", "IndexMap"];

#[derive(Default)]
struct Count {
    classes: BTreeMap<usize, usize>,
    examples: BTreeMap<usize, Vec<String>>,
    /// Associated types that an impl sets to a type with a borrow, as iterators do.
    borrowed_items: usize,
    lending: usize,
    no_borrow: usize,
    /// Results that need only some of the lifetimes behind the argument they come from. A
    /// dependence that is not split into parts keeps the others alive as well.
    merged: usize,
}

/// What encloses a signature.
#[derive(Default, Clone)]
struct Scope {
    self_lifetimes: Vec<String>,
    items: HashMap<String, Vec<String>>,
    /// The lifetimes in the bounds of type parameters: a value of type `R: ReadRef<'a>` holds `'a`.
    params: HashMap<String, Vec<String>>,
}

impl Scope {
    fn with(&self, g: &Generics) -> Scope {
        let mut out = self.clone();
        let named = |bounds: &mut dyn Iterator<Item = &TypeParamBound>| -> Vec<String> {
            let mut found = Vec::new();
            for b in bounds {
                match b {
                    TypeParamBound::Lifetime(l) => found.push(l.ident.to_string()),
                    TypeParamBound::Trait(t) => {
                        for s in &t.path.segments {
                            if let PathArguments::AngleBracketed(a) = &s.arguments {
                                found.extend(a.args.iter().filter_map(|a| if let GenericArgument::Lifetime(l) = a { Some(l.ident.to_string()) } else { None }));
                            }
                        }
                    }
                    _ => {}
                }
            }
            found.retain(|l| l != "static" && l != "_");
            found
        };
        for t in g.type_params() {
            out.params.entry(t.ident.to_string()).or_default().extend(named(&mut t.bounds.iter()));
        }
        for w in g.where_clause.iter().flat_map(|w| &w.predicates) {
            if let WherePredicate::Type(PredicateType { bounded_ty: Type::Path(p), bounds, .. }) = w {
                if let Some(id) = p.path.get_ident() {
                    out.params.entry(id.to_string()).or_default().extend(named(&mut bounds.iter()));
                }
            }
        }
        out
    }
}

/// Collects the lifetimes in a type.
struct Scan<'a> {
    types: &'a HashMap<String, usize>,
    scope: &'a Scope,
    fresh: &'a mut usize,
    /// What a lifetime that is not written means, in a result.
    elided: Option<String>,
    found: Vec<String>,
    heap: usize,
    in_heap: bool,
    closure: bool,
}

impl<'a> Scan<'a> {
    fn new(types: &'a HashMap<String, usize>, scope: &'a Scope, fresh: &'a mut usize, elided: Option<String>) -> Scan<'a> {
        Scan { types, scope, fresh, elided, found: vec![], heap: 0, in_heap: false, closure: false }
    }
    fn add(&mut self, l: Option<&Lifetime>) {
        let name = match l.map(|l| l.ident.to_string()) {
            Some(n) if n != "_" => n,
            _ => self.elided.clone().unwrap_or_else(|| {
                *self.fresh += 1;
                format!("#{}", self.fresh)
            }),
        };
        self.name(name);
    }
    fn name(&mut self, name: String) {
        if name != "static" {
            self.in_heap |= self.heap > 0;
            self.found.push(name);
        }
    }
    fn bounds<'b>(&mut self, bounds: impl IntoIterator<Item = &'b TypeParamBound>) {
        for b in bounds {
            match b {
                TypeParamBound::Lifetime(l) => self.add(Some(l)),
                TypeParamBound::Trait(t) => self.path(&t.path),
                _ => {}
            }
        }
    }
    fn output(&mut self, r: &ReturnType) {
        if let ReturnType::Type(_, t) = r {
            let mut inner = Scan::new(self.types, self.scope, self.fresh, None);
            inner.ty(t);
            self.closure |= !inner.found.is_empty();
        }
    }
    fn path(&mut self, p: &syn::Path) {
        let first = p.segments[0].ident.to_string();
        if first == "Self" {
            let own = match p.segments.iter().nth(1) {
                None => self.scope.self_lifetimes.clone(),
                Some(s) => {
                    // `Self::Token<'_>` holds what is written, besides what its definition holds.
                    if let PathArguments::AngleBracketed(a) = &s.arguments {
                        a.args.iter().for_each(|a| if let GenericArgument::Lifetime(l) = a { self.add(Some(l)) });
                    }
                    self.scope.items.get(&s.ident.to_string()).cloned().unwrap_or_default()
                }
            };
            own.into_iter().for_each(|l| self.name(l));
            return;
        }
        if let Some(held) = p.get_ident().and_then(|i| self.scope.params.get(&i.to_string())) {
            held.clone().into_iter().for_each(|l| self.name(l));
            return;
        }
        for s in &p.segments {
            let name = s.ident.to_string();
            let mut written = false;
            match &s.arguments {
                PathArguments::AngleBracketed(a) => {
                    let heap = HEAP.contains(&name.as_str()) as usize;
                    self.heap += heap;
                    for arg in &a.args {
                        match arg {
                            GenericArgument::Lifetime(l) => {
                                written = true;
                                self.add(Some(l));
                            }
                            GenericArgument::Type(t) => self.ty(t),
                            GenericArgument::AssocType(t) => self.ty(&t.ty),
                            GenericArgument::Constraint(c) => self.bounds(&c.bounds),
                            _ => {}
                        }
                    }
                    self.heap -= heap;
                }
                PathArguments::Parenthesized(f) => self.output(&f.output),
                PathArguments::None => {}
            }
            if !written {
                for _ in 0..self.types.get(&name).copied().unwrap_or(0) {
                    self.add(None);
                }
            }
        }
    }
    fn ty(&mut self, t: &Type) {
        match t {
            Type::Reference(r) => {
                self.add(r.lifetime.as_ref());
                self.ty(&r.elem);
            }
            Type::Path(p) => {
                if let Some(q) = &p.qself {
                    self.ty(&q.ty);
                }
                self.path(&p.path);
            }
            Type::Tuple(t) => t.elems.iter().for_each(|e| self.ty(e)),
            Type::Array(a) => self.ty(&a.elem),
            Type::Slice(s) => self.ty(&s.elem),
            Type::Paren(p) => self.ty(&p.elem),
            Type::Group(g) => self.ty(&g.elem),
            Type::Ptr(p) => self.ty(&p.elem),
            Type::TraitObject(o) => self.bounds(&o.bounds),
            Type::ImplTrait(i) => self.bounds(&i.bounds),
            Type::BareFn(f) => self.output(&f.output),
            _ => {}
        }
    }
}

#[derive(Default, Debug)]
struct Param {
    /// The parameter's own borrow, and whether it is exclusive.
    outer: Option<(String, bool)>,
    /// Lifetimes behind that borrow, or in a value.
    inner: Vec<String>,
}

struct Crate<'c> {
    types: HashMap<String, usize>,
    count: &'c mut Count,
    fresh: usize,
    file: String,
}

fn for_tests(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("test") || a.path().is_ident("cfg") && a.parse_args::<syn::Path>().is_ok_and(|p| p.is_ident("test"))
    })
}

impl Crate<'_> {
    fn add(&mut self, class: usize, name: &str) {
        *self.count.classes.entry(class).or_default() += 1;
        let list = self.count.examples.entry(class).or_default();
        if list.len() < 400 {
            list.push(format!("{} {name}", self.file));
        }
    }

    fn param(&mut self, t: &Type, scope: &Scope, flags: &mut (bool, bool)) -> Param {
        // `Pin<&mut Self>` is a borrow like `&mut Self`.
        if let Type::Path(p) = t {
            if let Some(PathSegment { ident, arguments: PathArguments::AngleBracketed(a) }) = p.path.segments.last() {
                if let (true, Some(GenericArgument::Type(inner))) = (ident == "Pin", a.args.first()) {
                    return self.param(inner, scope, flags);
                }
            }
        }
        let mut scan = Scan::new(&self.types, scope, &mut self.fresh, None);
        let mut out = Param::default();
        let mut rest = t;
        if let Type::Reference(r) = t {
            scan.add(r.lifetime.as_ref());
            out.outer = Some((scan.found.pop().unwrap_or("static".into()), r.mutability.is_some()));
            rest = &r.elem;
        }
        scan.ty(rest);
        flags.0 |= scan.in_heap;
        flags.1 |= scan.closure;
        out.inner = scan.found;
        out
    }

    fn signature(&mut self, s: &Signature, scope: &Scope) {
        let scope = &scope.with(&s.generics);
        let mut flags = (false, false); // heap, closure
        let mut params = Vec::new();
        let mut receiver = None;
        for a in &s.inputs {
            let p = match a {
                FnArg::Receiver(r) => {
                    let p = self.param(&r.ty, scope, &mut (false, false));
                    receiver = p.outer.as_ref().map(|o| o.0.clone());
                    p
                }
                FnArg::Typed(t) => self.param(&t.ty, scope, &mut flags),
            };
            params.push(p);
        }
        // Closures are usually bounds of type parameters.
        let mut longer: Vec<(String, String)> = Vec::new();
        let mut scan = Scan::new(&self.types, scope, &mut self.fresh, None);
        for g in &s.generics.params {
            match g {
                GenericParam::Type(t) => scan.bounds(&t.bounds),
                GenericParam::Lifetime(l) => longer.extend(l.bounds.iter().map(|b| (l.lifetime.ident.to_string(), b.ident.to_string()))),
                _ => {}
            }
        }
        for w in s.generics.where_clause.iter().flat_map(|w| &w.predicates) {
            match w {
                WherePredicate::Type(t) => scan.bounds(&t.bounds),
                WherePredicate::Lifetime(l) => longer.extend(l.bounds.iter().map(|b| (l.lifetime.ident.to_string(), b.ident.to_string()))),
                _ => {}
            }
        }
        flags.1 |= scan.closure;
        // A lifetime that is left out in the result is the receiver's, or the only one there is.
        let mut all: Vec<&String> = params.iter().flat_map(|p| p.outer.iter().map(|o| &o.0).chain(&p.inner)).collect();
        all.sort();
        all.dedup();
        let elided = receiver.or_else(|| (all.len() == 1).then(|| all[0].clone())).unwrap_or("?".into());
        let mut result = Vec::new();
        if let ReturnType::Type(_, t) = &s.output {
            let mut scan = Scan::new(&self.types, scope, &mut self.fresh, Some(elided));
            scan.ty(t);
            flags.0 |= scan.in_heap;
            flags.1 |= scan.closure;
            result = scan.found;
        }
        if params.iter().all(|p| p.outer.is_none() && p.inner.is_empty()) && result.is_empty() && !flags.1 {
            self.count.no_borrow += 1;
            return;
        }
        let mut class = 0;
        // `&mut Vec<&'a T>` and `&'a T`: the second can end up in the first.
        for (i, p) in params.iter().enumerate().filter(|(_, p)| p.outer.as_ref().is_some_and(|o| o.1)) {
            let other = |l: &String| params.iter().enumerate().any(|(j, q)| j != i && (q.outer.as_ref().is_some_and(|o| o.0 == *l) || q.inner.contains(l)));
            if p.inner.iter().any(other) {
                class = 1;
            }
        }
        for l in &result {
            let direct = |l: &String| params.iter().any(|p| p.outer.as_ref().is_some_and(|o| o.0 == *l) || p.outer.is_none() && p.inner.contains(l));
            let behind = |l: &String, exclusive: bool| params.iter().any(|p| p.outer.as_ref().is_some_and(|o| o.1 == exclusive) && p.inner.contains(l));
            let from: Vec<String> = [l.clone()].into_iter().chain(longer.iter().filter(|x| x.1 == *l).map(|x| x.0.clone())).collect();
            class = class.max(if from.iter().any(&direct) {
                2
            } else if from.iter().any(|l| behind(l, false)) {
                3
            } else if from.iter().any(|l| behind(l, true)) {
                if ["next", "next_back", "nth", "nth_back", "last", "peek"].contains(&s.ident.to_string().as_str()) { 5 } else { 4 }
            } else {
                8
            });
        }
        if (3..=5).contains(&class) {
            let from = params.iter().find(|p| p.outer.is_some() && p.inner.iter().any(|l| result.contains(l)));
            self.count.merged += from.is_some_and(|p| p.inner.iter().any(|l| !result.contains(l))) as usize;
        }
        if flags.1 {
            class = class.max(6);
        }
        if flags.0 {
            class = class.max(7);
        }
        self.add(class, &s.ident.to_string());
    }

    fn data(&mut self, ident: &Ident, generics: &Generics, fields: Vec<&Type>) {
        let n = generics.lifetimes().count();
        let scope = Scope::default();
        let mut scan = Scan::new(&self.types, &scope, &mut self.fresh, None);
        fields.into_iter().for_each(|t| scan.ty(t));
        let (heap, any) = (scan.in_heap, !scan.found.is_empty());
        if n > 0 || any {
            self.add(if heap { 11 } else if n > 1 { 10 } else { 9 }, &ident.to_string());
        }
    }

    fn items(&mut self, items: &[Item]) {
        for item in items {
            match item {
                Item::Mod(m) if !for_tests(&m.attrs) && m.ident != "tests" => {
                    if let Some((_, items)) = &m.content {
                        self.items(items);
                    }
                }
                Item::Fn(f) if !for_tests(&f.attrs) => self.signature(&f.sig, &Scope::default()),
                Item::Struct(s) => self.data(&s.ident, &s.generics, s.fields.iter().map(|f| &f.ty).collect()),
                Item::Enum(e) => self.data(&e.ident, &e.generics, e.variants.iter().flat_map(|v| v.fields.iter().map(|f| &f.ty)).collect()),
                Item::Union(u) => self.data(&u.ident, &u.generics, u.fields.named.iter().map(|f| &f.ty).collect()),
                Item::Trait(t) if !for_tests(&t.attrs) => {
                    if t.generics.lifetimes().count() > 0 {
                        self.add(12, &t.ident.to_string());
                    }
                    // A value whose type implements `Reader<'a>` holds `'a`.
                    let own = t.generics.lifetimes().map(|l| l.lifetime.ident.to_string()).collect();
                    let scope = Scope { self_lifetimes: own, ..Scope::default() }.with(&t.generics);
                    for i in &t.items {
                        match i {
                            TraitItem::Fn(f) => self.signature(&f.sig, &scope),
                            TraitItem::Type(a) if a.generics.lifetimes().count() > 0 => self.count.lending += 1,
                            _ => {}
                        }
                    }
                }
                Item::Impl(i) if !for_tests(&i.attrs) => {
                    let empty = Scope::default().with(&i.generics);
                    let mut scan = Scan::new(&self.types, &empty, &mut self.fresh, None);
                    scan.ty(&i.self_ty);
                    let mut scope = Scope { self_lifetimes: scan.found, ..empty.clone() };
                    for x in &i.items {
                        if let ImplItem::Type(a) = x {
                            let mut scan = Scan::new(&self.types, &scope, &mut self.fresh, None);
                            scan.ty(&a.ty);
                            self.count.borrowed_items += !scan.found.is_empty() as usize;
                            // Its own parameters are filled in where it is used.
                            let own: Vec<String> = a.generics.lifetimes().map(|l| l.lifetime.ident.to_string()).collect();
                            let found = scan.found.into_iter().filter(|l| !own.contains(l)).collect();
                            scope.items.insert(a.ident.to_string(), found);
                        }
                    }
                    for x in &i.items {
                        if let ImplItem::Fn(f) = x {
                            if !for_tests(&f.attrs) {
                                self.signature(&f.sig, &scope);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() && !p.ends_with("tests") {
            files(&p, out);
        } else if p.extension().is_some_and(|e| e == "rs") && !p.ends_with("tests.rs") && !p.ends_with("test.rs") {
            out.push(p);
        }
    }
}

fn types_of(items: &[Item], out: &mut HashMap<String, usize>) {
    for i in items {
        let (name, g) = match i {
            Item::Struct(s) => (&s.ident, &s.generics),
            Item::Enum(s) => (&s.ident, &s.generics),
            Item::Type(s) => (&s.ident, &s.generics),
            Item::Mod(m) => {
                m.content.iter().for_each(|c| types_of(&c.1, out));
                continue;
            }
            _ => continue,
        };
        let n = g.lifetimes().count();
        // Two types of one name that differ are not told apart, and count as having none.
        let known = out.entry(name.to_string()).or_insert(n);
        if *known != n {
            *known = 0;
        }
    }
}

fn main() {
    let show = std::env::var("E4_SHOW").ok().and_then(|n| n.parse::<usize>().ok());
    let mut total = Count::default();
    println!("| Crate | {} |", (0..CLASSES.len()).map(|i| i.to_string()).collect::<Vec<_>>().join(" | "));
    println!("|---|{}", "---:|".repeat(CLASSES.len()));
    for dir in std::env::args().skip(1) {
        let mut paths = Vec::new();
        files(&Path::new(&dir).join("src"), &mut paths);
        let parsed: Vec<(String, File)> = paths
            .iter()
            .filter_map(|p| Some((p.strip_prefix(&dir).ok()?.display().to_string(), parse_file(&std::fs::read_to_string(p).ok()?).ok()?)))
            .collect();
        assert!(parsed.len() * 10 >= paths.len() * 9, "{dir}: only {} of {} files parse", parsed.len(), paths.len());
        let mut types = HashMap::new();
        parsed.iter().for_each(|(_, f)| types_of(&f.items, &mut types));
        let name = Path::new(&dir).file_name().unwrap().to_string_lossy().to_string();
        let mut count = Count::default();
        let mut c = Crate { types: HashMap::new(), count: &mut count, fresh: 0, file: String::new() };
        for (path, f) in &parsed {
            c.file = format!("{name}/{path}");
            let mut own = HashMap::new();
            types_of(&f.items, &mut own);
            c.types = types.clone();
            c.types.extend(own);
            c.items(&f.items);
        }
        println!("| {name} | {} |", (0..CLASSES.len()).map(|i| count.classes.get(&i).unwrap_or(&0).to_string()).collect::<Vec<_>>().join(" | "));
        for (k, v) in count.classes {
            *total.classes.entry(k).or_default() += v;
        }
        for (k, v) in count.examples {
            total.examples.entry(k).or_default().extend(v);
        }
        total.borrowed_items += count.borrowed_items;
        total.lending += count.lending;
        total.no_borrow += count.no_borrow;
        total.merged += count.merged;
    }
    let all: usize = total.classes.values().sum();
    println!();
    for (i, name) in CLASSES.iter().enumerate() {
        let n = total.classes.get(&i).unwrap_or(&0);
        println!("{i:2} {name:45} {n:6} {:6.2}%", 100.0 * *n as f64 / all as f64);
    }
    println!("   all {all}; functions without a borrow {}; associated types that are borrows {}; lending associated types {}; merged {}", total.no_borrow, total.borrowed_items, total.lending, total.merged);
    if let Some(class) = show {
        let list = &total.examples[&class];
        let step = (list.len() / 25).max(1);
        list.iter().step_by(step).for_each(|x| println!("  {x}"));
    }
}
