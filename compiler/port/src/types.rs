//! Types, written ones and inferred ones.
use crate::Port;
use ra_ap_hir::{Adt, ModuleDef, PathResolution, Type};
use ra_ap_syntax::ast::{self, AstNode, HasGenericArgs, HasTypeBounds};

/// Types of which there are only values that last for ever: a borrow of one is always `static`.
pub const FOR_EVER: &[&str] = &["Target", "Feature", "Grammar", "KindInfo"];

/// `static Vec[str]` and the like cannot stand in an expression (SYN-36).
pub fn speakable(t: &str) -> bool {
    !(t.contains("static ") || t.contains("dyn ") || t.contains("fn("))
}

/// What a closure may do that somebody calls.
pub const EFFECTS: &str = "effects [alloc, trap]";

/// A type of Rust's library, and what stands for it here: where it comes from, and its name.
pub fn library(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name {
        "Vec" => ("", "Vec"),
        "String" => ("", "String"),
        "Box" => ("", "Box"),
        "Option" => ("", "Option"),
        "Result" => ("", "Result"),
        "Rc" | "Arc" => ("alloc.rc.Rc", "Rc"),
        "Instant" => ("opc.support.Instant", "Instant"),
        "Weak" => ("alloc.rc.Weak", "Weak"),
        "Cell" => ("core.cell.Cell", "Cell"),
        "RefCell" => ("core.cell.RefCell", "RefCell"),
        "OnceCell" | "OnceLock" => ("opc.support.OnceCell", "OnceCell"),
        "HashMap" | "FxHashMap" => ("alloc.map.HashMap", "HashMap"),
        "HashSet" | "FxHashSet" => ("alloc.map.HashSet", "HashSet"),
        "BTreeMap" => ("alloc.btree.BTreeMap", "BTreeMap"),
        "BTreeSet" => ("alloc.btree.BTreeSet", "BTreeSet"),
        "VecDeque" => ("alloc.deque.VecDeque", "VecDeque"),
        "BinaryHeap" => ("alloc.heap.BinaryHeap", "BinaryHeap"),
        "Ordering" => ("core.cmp.Ordering", "Ordering"),
        "Reverse" => ("core.cmp.Reverse", "Reverse"),
        "Range" => ("core.range.Range", "Range"),
        "RangeInclusive" => ("core.range.Range", "Range"),
        "Formatter" => ("", "String"),
        "Ref" => ("core.cell.Ref", "Ref"),
        "RefMut" => ("core.cell.RefMut", "RefMut"),
        "PathBuf" => ("", "String"),
        "Path" => ("", "str"),
        "Peekable" => ("core.iter.Peekable", "Peekable"),
        "Chars" => ("core.str.Chars", "Chars"),
        "CharIndices" => ("core.str.CharIndices", "CharIndices"),
        "Lines" => ("core.str.Lines", "Lines"),
        "IntoIter" => ("alloc.vec.IntoIter", "IntoIter"),
        "Iter" => ("core.span.Items", "Items"),
        _ => return None,
    })
}

impl<'db> Port<'db> {
    pub fn known(&self, name: &str) -> Option<String> {
        let (from, name) = library(name)?;
        if !from.is_empty() {
            self.uses.borrow_mut().insert(from.to_string());
        }
        Some(name.to_string())
    }

    /// A type that was inferred. None if there is no way to write it, as for a closure.
    pub fn ty(&self, t: &Type<'db>) -> Option<String> {
        let db = self.db;
        if t.is_unit() {
            return Some("()".into());
        }
        if t.is_never() {
            return Some("never".into());
        }
        if t.is_fn()
            && let Some(c) = t.as_callable(db)
        {
            let params: Option<Vec<String>> = c.params().iter().map(|p| self.ty(p.ty())).collect();
            let ret = c.return_type();
            return Some(format!("fn({}) {EFFECTS}{}", params?.join(", "), if ret.is_unit() { String::new() } else { format!(" -> {}", self.ty(&ret)?) }));
        }
        if let Some((inner, m)) = t.as_reference() {
            let mutable = m.is_mut();
            if inner.is_str() {
                return Some("str".into());
            }
            if let Some(e) = inner.as_slice() {
                let text = format!("{}[{}]", if mutable { "SpanMut" } else { "Span" }, self.ty(&e)?);
                return Some(if self.lasts(&text) { format!("static {text}") } else { text });
            }
            if let Some(t) = inner.as_dyn_trait() {
                let name = self.item(t)?;
                return Some(format!("&{}dyn {name}", if mutable { "mut " } else { "" }));
            }
            let text = self.ty(&inner)?;
            let forever = if !mutable && self.lasts(&format!("&{text}")) { "static " } else { "" };
            return Some(format!("{forever}&{}{text}", if mutable { "mut " } else { "" }).replace("&&", "& &").replace("&&", "& &"));
        }
        if t.is_raw_ptr() {
            let inner = t.remove_raw_ptr()?;
            return Some(format!("{}[{}]", self.library("core.ptr.Ptr"), self.ty(&inner)?));
        }
        if let Some(b) = t.as_builtin() {
            return Some(match b.name().as_str() {
                "str" => "String".into(), // only behind a pointer that owns it
                n => n.to_string(),
            });
        }
        if let Some(e) = t.as_slice() {
            return Some(format!("Vec[{}]", self.ty(&e)?)); // the same
        }
        if let Some((e, n)) = t.as_array(db) {
            return Some(format!("[{}; {n}]", self.ty(&e)?));
        }
        if t.is_tuple() {
            let parts: Option<Vec<String>> = t.tuple_fields(db).iter().map(|x| self.ty(x)).collect();
            return Some(format!("({})", parts?.join(", ")));
        }
        if let Some((adt, args)) = t.as_adt_with_args() {
            // Why something could not be read does not matter to anybody.
            if matches!(adt.name(db).as_str(), "ParseIntError" | "ParseFloatError" | "ParseBoolError" | "TryFromIntError" | "Utf8Error" | "FromUtf8Error" | "TryFromSliceError" | "CharTryFromError") {
                return Some("()".into());
            }
            if adt.name(db).as_str() == "Formatter" {
                return Some("String".into());
            }
            let name = match self.item(adt) {
                Some(n) => n,
                None => self.known(adt.name(db).as_str())?,
            };
            let mut list = Vec::new();
            for a in args {
                // A lifetime.
                let Some(a) = a else { continue };
                // The hasher and the allocator.
                if matches!(&a.as_adt(), Some(x) if matches!(x.name(db).as_str(), "RandomState" | "FxBuildHasher" | "BuildHasherDefault" | "Global" | "FxHasher")) {
                    continue;
                }
                list.push(self.ty(&a)?);
            }
            if name == "String" || name == "Formatter" {
                list.clear();
            }
            return Some(if list.is_empty() { name } else { format!("{name}[{}]", list.join(", ")) });
        }
        if let Some(p) = t.as_type_param(db) {
            return Some(p.name(db).as_str().to_string());
        }
        None
    }

    fn lifetime(&self, l: Option<ast::Lifetime>) -> bool {
        l.is_some_and(|l| l.text() == "'static" || self.trees.get() && Self::of_a_tree(&self.here.borrow(), l.text().trim_start_matches('\'')))
    }

    /// Whether a crate is one of those in which `'a` names borrows from the syntax trees. The trees are there for ever here.
    pub fn from_trees(name: &str) -> bool {
        matches!(name.trim_start_matches("opoka_"), "types" | "mir" | "own" | "interp" | "lower" | "query")
    }

    pub fn is_of_trees(&self, lifetime: &str) -> bool {
        Self::of_a_tree(&self.here.borrow(), lifetime.trim_start_matches('\''))
    }
    fn of_a_tree(krate: &str, lifetime: &str) -> bool {
        Self::from_trees(krate) && (lifetime == "a" || lifetime == "n" && krate.ends_with("types"))
    }

    /// The lifetimes of a type of the program, each with whether its borrows are there for ever.
    pub fn lifetimes_of(&self, a: Adt) -> Vec<bool> {
        let of = a.module(self.db).krate(self.db).display_name(self.db).map(|n| n.crate_name().as_str().to_string()).unwrap_or_default();
        ra_ap_hir::GenericDef::from(a).lifetime_params(self.db).iter().map(|l| Self::of_a_tree(&of, l.name(self.db).as_str().trim_start_matches('\''))).collect()
    }
    /// Whether values of a type can hold borrows that end.
    pub fn holds(&self, a: Adt) -> bool {
        self.lifetimes_of(a).contains(&false)
    }
    /// What the parameter of a closure says that somebody else calls: only nothing about what stays, since Opoka knows.
    pub fn taken(&self, t: &str) -> String {
        crate::body::loose(t)
    }
    /// Whether what is borrowed is there for ever, whatever the borrow says.
    pub fn lasts(&self, t: &str) -> bool {
        t.strip_prefix('&').is_some_and(|t| FOR_EVER.contains(&t)) || self.trees.get() && matches!(t, "&Node" | "Span[Node]")
    }

    /// A type as somebody wrote it. What it borrows for ever is `static`.
    pub fn written(&self, t: &ast::Type) -> String {
        self.shape(t)
    }
    fn shape(&self, t: &ast::Type) -> String {
        match t {
            ast::Type::RefType(r) if self.lifetime(r.lifetime()) || self.fixed.get() && r.lifetime().is_none() => format!("static {}", self.reference_type(r)),
            ast::Type::RefType(r) => {
                let text = self.reference_type(r);
                if self.lasts(&text) { format!("static {text}") } else { text }
            }
            ast::Type::SliceType(s) => format!("Vec[{}]", self.shape(&s.ty().unwrap())),
            ast::Type::ArrayType(a) => {
                let n = a.const_arg().map_or(String::new(), |c| c.syntax().text().to_string());
                let known = a.const_arg().and_then(|c| c.expr()).and_then(|e| if let ast::Expr::PathExpr(p) = e { p.path() } else { None }).and_then(|p| self.sema.resolve_path(&p));
                let n = if let Some(PathResolution::Def(d @ ModuleDef::Const(_))) = known { self.item(d).unwrap_or(n) } else { n };
                format!("[{}; {}]", self.shape(&a.ty().unwrap()), n.rsplit("::").next().unwrap())
            }
            ast::Type::TupleType(t) => format!("({})", t.fields().map(|f| self.shape(&f)).collect::<Vec<_>>().join(", ")),
            ast::Type::ParenType(p) => self.shape(&p.ty().unwrap()),
            ast::Type::NeverType(_) => "never".into(),
            ast::Type::FnPtrType(f) => {
                let fixed = self.fixed.replace(false);
                let params: Vec<String> = f.param_list().into_iter().flat_map(|p| p.params()).filter_map(|p| p.ty()).map(|t| self.written(&t)).collect();
                let ret = f.ret_type().and_then(|r| r.ty()).map_or(String::new(), |t| format!(" -> {}", self.written(&t)));
                self.fixed.set(fixed);
                format!("fn({}) {EFFECTS}{ret}", params.join(", "))
            }
            ast::Type::ForType(f) => self.shape(&f.ty().unwrap()),
            ast::Type::DynTraitType(d) => {
                let bound = d.type_bound_list().unwrap().bounds().find_map(|b| b.ty()).unwrap();
                format!("dyn {}", self.callable(&bound).map(|c| format!("fn{}", &c[c.find('(').unwrap()..])).unwrap_or_else(|| self.written(&bound)))
            }
            ast::Type::PathType(p) => self.path_type(&p.path().unwrap()),
            ast::Type::PtrType(p) => format!("{}[{}]", self.library("core.ptr.Ptr"), self.shape(&p.ty().unwrap())),
            ast::Type::InferType(_) => "_".into(),
            // Its values are in a list.
            ast::Type::ImplTraitType(i) => format!("{}[{}]", self.library("alloc.vec.IntoIter"), self.item_of(i)),
            other => {
                self.problem(format!("type {}", other.syntax().text()));
                "()".into()
            }
        }
    }

    /// The type of a constant or a static, whose borrows are all there for ever.
    pub fn lasting_type(&self, t: &ast::Type) -> String {
        let fixed = self.fixed.replace(true);
        let out = self.written(t);
        self.fixed.set(fixed);
        out
    }
    /// Whether a function is one of the program, so that its declaration is written too.
    pub fn is_written(&self, f: ra_ap_hir::Function) -> bool {
        let krate = f.module(self.db).krate(self.db);
        krate.display_name(self.db).is_some_and(|n| n.crate_name().as_str().starts_with("opoka_"))
    }

    fn reference_type(&self, r: &ast::RefType) -> String {
        let inner = r.ty().unwrap();
        let mutable = r.mut_token().is_some();
        if let ast::Type::SliceType(s) = &inner {
            return format!("{}[{}]", if mutable { "SpanMut" } else { "Span" }, self.shape(&s.ty().unwrap()));
        }
        let text = self.shape(&inner);
        if let ast::Type::PathType(p) = &inner
            && matches!(p.path().map(|p| p.syntax().text().to_string()).as_deref(), Some("str" | "Path"))
        {
            return "str".into();
        }
        let text = text.strip_prefix("dyn ").filter(|t| t.starts_with("fn(")).map(str::to_string).unwrap_or(text);
        let space = if text.starts_with('&') { " " } else { "" };
        format!("&{}{space}{text}", if mutable { "mut " } else { "" })
    }

    /// `&mut dyn FnMut(A) -> B`: the bound. A function that takes one is generic.
    pub fn changing_closure(&self, t: &ast::Type) -> Option<String> {
        let ast::Type::RefType(r) = t else { return None };
        r.mut_token()?;
        let mut inner = r.ty()?;
        while let ast::Type::ParenType(p) = &inner {
            inner = p.ty()?;
        }
        let ast::Type::DynTraitType(d) = inner else { return None };
        d.type_bound_list()?.bounds().filter_map(|b| b.ty()).find_map(|b| self.callable(&b))
    }

    /// `Fn(A) -> B` as a bound.
    pub fn callable(&self, t: &ast::Type) -> Option<String> {
        let ast::Type::PathType(p) = t else { return None };
        let segment = p.path()?.segment()?;
        let list = segment.parenthesized_arg_list()?;
        let params: Vec<String> = list.type_args().filter_map(|a| a.ty()).map(|t| self.written(&t)).collect();
        let ret = segment.ret_type().and_then(|r| r.ty()).map_or(String::new(), |t| format!(" -> {}", self.written(&t)));
        Some(format!("{}({}) {EFFECTS}{ret}", segment.name_ref()?.text(), params.join(", ")))
    }

    fn path_type(&self, p: &ast::Path) -> String {
        let segment = p.segment().unwrap();
        let args: Vec<String> = segment.generic_arg_list().into_iter().flat_map(|l| l.generic_args()).filter_map(|a| match a {
            ast::GenericArg::TypeArg(t) => t.ty().map(|t| self.shape(&t)),
            ast::GenericArg::ConstArg(c) => Some(c.syntax().text().to_string()),
            _ => None,
        }).collect();
        let raw = segment.name_ref().map(|n| n.text().to_string()).unwrap_or_default();
        let name = match self.sema.resolve_path(p) {
            Some(PathResolution::Def(ModuleDef::TypeAlias(_))) if p.qualifier().is_some_and(|q| q.syntax().text() == "Self") => {
                // `DerefMut` has the type of `Deref`.
                let of = |i: &ast::Impl| i.self_ty().map(|t| t.syntax().text().to_string().split('<').next().unwrap().to_string());
                let me = p.syntax().ancestors().find_map(ast::Impl::cast).and_then(|i| of(&i));
                let whole = p.syntax().ancestors().last().into_iter().flat_map(|f| f.descendants()).filter_map(ast::Impl::cast).filter(|i| of(i) == me).find_map(|i| {
                    i.assoc_item_list()?.assoc_items().find_map(|a| match a {
                        ast::AssocItem::TypeAlias(t) if ra_ap_syntax::ast::HasName::name(&t)?.text() == raw.as_str() => Some(self.written(&t.ty()?)),
                        _ => None,
                    })
                });
                return whole.unwrap_or_else(|| format!("Self.{raw}"));
            }
            Some(PathResolution::Def(d @ (ModuleDef::Adt(_) | ModuleDef::Trait(_) | ModuleDef::TypeAlias(_)))) => {
                let known = match d {
                    ModuleDef::Adt(a) => self.item(a).or_else(|| self.known(a.name(self.db).as_str())),
                    // An alias of the library, as `FxHashMap`.
                    ModuleDef::TypeAlias(a) => self.item(a).or_else(|| self.known(a.name(self.db).as_str())),
                    d => self.item(d),
                };
                if let ModuleDef::TypeAlias(a) = d
                    && a.name(self.db).as_str() == "Result"
                {
                    // `fmt::Result`: whoever writes text cannot fail here.
                    return "()".into();
                }
                known.unwrap_or_else(|| match raw.as_str() {
                    "Display" | "Debug" => "Format".into(),
                    "Iterator" | "DoubleEndedIterator" | "ExactSizeIterator" | "Clone" | "Copy" | "PartialEq" | "Eq" | "Ord" | "PartialOrd" | "Hash" | "Default" | "Drop" => raw.clone(),
                    _ => {
                        self.problem(format!("unknown type {raw}"));
                        raw.clone()
                    }
                })
            }
            Some(PathResolution::Def(ModuleDef::BuiltinType(_))) => return if raw == "str" { "String".into() } else { raw },
            Some(PathResolution::SelfType(_)) | None if raw == "Self" => "Self".into(),
            _ if raw == "Self" => "Self".into(),
            Some(PathResolution::TypeParam(t)) => t.name(self.db).as_str().to_string(),
            _ => {
                // `Self::Item`, `I::Item`.
                return p.syntax().text().to_string().replace("::", ".");
            }
        };
        // `Name<'static>`, unless what this lifetime stands for is there for ever anyway.
        let own = if let Some(PathResolution::Def(ModuleDef::Adt(a))) = self.sema.resolve_path(p) { self.lifetimes_of(a) } else { Vec::new() };
        let given = segment.generic_arg_list().into_iter().flat_map(|l| l.generic_args()).filter_map(|a| if let ast::GenericArg::LifetimeArg(l) = a { Some(self.lifetime(l.lifetime())) } else { None });
        let forever = given.enumerate().any(|(i, l)| l && !own.get(i).copied().unwrap_or(false));
        let name = if args.is_empty() || name == "String" { name } else { format!("{name}[{}]", args.join(", ")) };
        if forever { format!("static {name}") } else { name }
    }

    pub fn bounds(&self, b: &impl HasTypeBounds) -> Vec<String> {
        b.type_bound_list().into_iter().flat_map(|l| l.bounds()).filter_map(|b| b.ty()).filter(|t| !matches!(t.syntax().text().to_string().as_str(), "Sized" | "Send" | "Sync")).map(|t| self.callable(&t).unwrap_or_else(|| self.written(&t))).collect()
    }

    /// Whether a type says itself how it is shown.
    pub fn displays(&self, a: Adt) -> bool {
        ra_ap_hir::Impl::all_for_type(self.db, a.ty(self.db)).iter().any(|i| i.trait_(self.db).is_some_and(|t| t.name(self.db).as_str() == "Display"))
    }
    /// Whether a type is only a choice of names, which are shown to who looks for a mistake.
    pub fn is_choice(&self, a: Adt) -> bool {
        matches!(a, Adt::Enum(e) if e.variants(self.db).iter().all(|v| v.kind(self.db) == ra_ap_hir::StructKind::Unit)) && !self.displays(a)
    }

    /// Whether a closure can be called only once.
    pub fn once(&self, t: &Option<Type<'db>>) -> bool {
        t.as_ref().and_then(|t| t.as_closure()).is_some_and(|c| c.fn_trait(self.db) == ra_ap_hir::FnTrait::FnOnce)
    }

    /// Whether a value of this type can hold a borrow.
    pub fn borrows(&self, t: &Type<'db>) -> bool {
        let mut found = false;
        t.walk(self.db, |x| {
            found |= x.is_reference() || x.is_closure() || x.as_adt().is_some_and(|a| matches!(a, Adt::Struct(_) | Adt::Enum(_)) && self.holds(a));
        });
        found
    }
}
