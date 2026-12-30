//! Patterns: their types and bindings (TYP-49), and whether a `match` covers every value (TYP-50).

use crate::builtin;
use crate::check::{short, Fcx};
use crate::cx::*;
use crate::expr::unescape;
use crate::hir::*;
use crate::ty::*;
use opoka_diag::{Fix, Grade, Replacement};
use opoka_syntax::print::print_flat;
use opoka_tree::{field as f, Kind as K, Node};
use std::rc::Rc;

/// What a path in a pattern names.
enum Named {
    Variant(DefId, u32),
    Struct(DefId),
    Const(u128, Ty),
    Nothing,
}

impl<'c, 'a> Fcx<'c, 'a> {
    pub fn pattern(&mut self, n: &'a Node, ty: Ty, mode: Mode) -> Pat {
        self.pattern_in(n, ty, mode, &mut Vec::new(), &[])
    }

    /// `bound` collects the names of this pattern. `earlier` are those of the first alternative of an
    /// or-pattern, which the others bind again (SYN-41).
    fn pattern_in(&mut self, n: &'a Node, ty: Ty, mode: Mode, bound: &mut Vec<(&'a str, LocalId)>, earlier: &[(&'a str, LocalId)]) -> Pat {
        // A variable keeps `static`; to every other pattern it makes no difference.
        let ty = if n.kind == K::PatBind { self.cx.norm(ty, &self.env) } else { self.plain(ty) };
        let make = |kind, ty| Pat { kind, ty, span: n.span };
        let kind = self.kind(ty);
        if let (TyKind::Ref(inner) | TyKind::RefMut(inner), false) = (&*kind, matches!(n.kind, K::PatBind | K::PatWild | K::PatOr)) {
            let through = if mode == Mode::Ref || matches!(&*kind, TyKind::Ref(_)) { Mode::Ref } else { Mode::RefMut };
            let p = self.pattern_in(n, *inner, through, bound, earlier);
            return make(PatKind::Deref(Box::new(p)), ty);
        }
        match n.kind {
            K::PatWild => make(PatKind::Wild, ty),
            K::PatBind => {
                let name = n.text(f::PAT_BIND_NAME).unwrap_or("");
                let mut seen = ty;
                while let TyKind::Ref(x) | TyKind::RefMut(x) = &*self.kind(seen) {
                    seen = self.plain(*x);
                }
                if self.choosing && let TyKind::Adt(d, _) = &*self.kind(seen)
                    && self.cx.def(*d).kind == DefKind::Enum && let Some(v) = self.cx.variants(*d).iter().find(|v| v.name == name) {
                        let whole = format!("{}.{name}", self.cx.def(*d).name);
                        let hint = format!("write `{whole}`; a bare name is a new variable, which matches everything");
                        let replace = vec![Replacement { start: n.span.start as usize, end: n.span.end as usize, text: whole.clone() }];
                        let fix = v.fields.is_empty().then(|| Fix { title: format!("write `{whole}`"), grade: Grade::Auto, replace });
                        self.report_fixed("SYN-40", n, format!("`{name}` is a variant of `{}`, and here it would be a variable", self.cx.def(*d).name), Some(hint), fix.into_iter().collect());
                    }
                let types = &self.cx.types;
                let local = match mode {
                    _ if types.has_error(ty) => ty,
                    Mode::Value => ty,
                    Mode::Ref => types.mk(TyKind::Ref(ty)),
                    Mode::RefMut => types.mk(TyKind::RefMut(ty)),
                };
                let id = match earlier.iter().find(|x| x.0 == name) {
                    Some(&(_, id)) => {
                        let first = self.here().locals[id as usize].ty;
                        if first != local && !self.cx.types.has_error(first) && !self.cx.types.has_error(local) {
                            let message = format!("`{name}` is `{}` here and `{}` in the first alternative", self.show(local), self.show(first));
                            self.report("SYN-41", n, message, None);
                        }
                        id
                    }
                    None => self.declare(name, local, false, n.span),
                };
                bound.push((name, id));
                make(PatKind::Bind(id, mode), local)
            }
            K::PatOr => {
                let mut alts = Vec::new();
                let mut first: Vec<(&'a str, LocalId)> = earlier.to_vec();
                for (i, a) in n.list(f::PAT_OR_ALTS).iter().enumerate() {
                    let mut names: Vec<(&'a str, LocalId)> = Vec::new();
                    alts.push(self.pattern_in(a, ty, mode, &mut names, &first));
                    if i == 0 {
                        first.extend(names.iter().copied());
                        bound.extend(names);
                    }
                }
                make(PatKind::Or(alts), ty)
            }
            K::PatTuple => {
                let nodes = n.list(f::PAT_TUPLE_ELEMS);
                let types = match &*kind {
                    TyKind::Tuple(e) if e.len() == nodes.len() => e.clone(),
                    TyKind::Error => vec![ty; nodes.len()],
                    _ => {
                        self.wrong(n, ty);
                        vec![self.cx.types.error(); nodes.len()]
                    }
                };
                let elems = nodes.iter().zip(types).map(|(p, t)| self.pattern_in(p, t, mode, bound, earlier)).collect();
                make(PatKind::Tuple(elems), ty)
            }
            K::PatLit => match self.literal(n, n.text(f::PAT_LIT_VALUE).unwrap_or(""), ty) {
                Some(kind) => make(kind, ty),
                None => make(PatKind::Error, ty),
            },
            K::PatRange => {
                let (lo, hi) = (n.text(f::PAT_RANGE_LO).unwrap_or(""), n.text(f::PAT_RANGE_HI).unwrap_or(""));
                let (Some(PatKind::Int(a)), Some(PatKind::Int(b))) = (self.literal(n, lo, ty), self.literal(n, hi, ty)) else {
                    return make(PatKind::Error, ty);
                };
                let b = if n.flag(f::PAT_RANGE_INCLUSIVE) { b } else { b.wrapping_sub(1) };
                let signed = matches!(&*kind, TyKind::Int(i) if i.signed());
                if if signed { a as i128 > b as i128 } else { a > b } {
                    self.report("SYN-42", n, "this range is empty", None);
                    return make(PatKind::Error, ty);
                }
                make(PatKind::Range(a, b), ty)
            }
            K::PatPath => match self.named(n.texts(f::PAT_PATH_PATH), n) {
                Named::Variant(d, i) => {
                    if !self.of_type(n, d, ty) {
                        return make(PatKind::Error, ty);
                    }
                    let v = &self.cx.variants(d)[i as usize];
                    if !v.fields.is_empty() {
                        let text = print_flat(n);
                        self.report("SYN-43", n, format!("`{text}` has a payload"), Some(format!("write `{text}(..)` to match it whatever it holds")));
                    }
                    make(PatKind::Variant(d, i, Vec::new()), ty)
                }
                Named::Const(v, t) => {
                    if self.plain(t) != ty && !self.cx.types.has_error(ty) {
                        self.wrong(n, ty);
                        return make(PatKind::Error, ty);
                    }
                    make(PatKind::Int(v), ty)
                }
                Named::Struct(_) => {
                    let text = print_flat(n);
                    self.report("SYN-43", n, format!("`{text}` is a struct"), Some(format!("write `{text}(..)` to match one")));
                    make(PatKind::Error, ty)
                }
                Named::Nothing => make(PatKind::Error, ty),
            },
            K::PatCtor => {
                let (d, i) = match self.named(n.texts(f::PAT_CTOR_PATH), n) {
                    Named::Variant(d, i) => (d, i),
                    Named::Struct(d) => (d, 0),
                    other => {
                        if let Named::Const(..) = other {
                            self.report("SYN-40", n, "a constant has no payload", None);
                        }
                        self.poison(n, bound, earlier);
                        return make(PatKind::Error, ty);
                    }
                };
                if !self.of_type(n, d, ty) {
                    self.poison(n, bound, earlier);
                    return make(PatKind::Error, ty);
                }
                let args = if let TyKind::Adt(_, args) = &*kind { args.clone() } else { Vec::new() };
                let fields = self.sub_patterns(n, d, i, &args, mode, bound, earlier);
                make(PatKind::Variant(d, i, fields), ty)
            }
            _ => make(PatKind::Error, ty),
        }
    }

    /// Declares the names of a pattern that cannot be checked, so that their uses are not reported.
    fn poison(&mut self, n: &'a Node, bound: &mut Vec<(&'a str, LocalId)>, earlier: &[(&'a str, LocalId)]) {
        let error = self.cx.types.error();
        for name in opoka_syntax::names::bindings(n) {
            if !earlier.iter().any(|x| x.0 == name) {
                let id = self.declare(name, error, false, n.span);
                bound.push((name, id));
            }
        }
    }

    fn wrong(&self, n: &Node, ty: Ty) {
        let message = format!("this pattern does not match a `{}`", self.show(ty));
        self.report_fixed("TYP-49", n, message, None, self.other_literal(ty, n).into_iter().collect());
    }
    fn of_type(&self, n: &Node, d: DefId, ty: Ty) -> bool {
        match &*self.kind(ty) {
            TyKind::Adt(x, _) if *x == d => true,
            TyKind::Error => false,
            _ => {
                let message = format!("this pattern is for `{}`, and the value is a `{}`", self.cx.def(d).name, self.show(ty));
                self.report("TYP-49", n, message, None);
                false
            }
        }
    }

    fn literal(&mut self, n: &Node, lexeme: &str, ty: Ty) -> Option<PatKind> {
        let kind = self.kind(ty);
        if let TyKind::Error = &*kind {
            return None;
        }
        match (lexeme.chars().next()?, &*kind) {
            ('t', TyKind::Bool) => Some(PatKind::Int(1)),
            ('f', TyKind::Bool) => Some(PatKind::Int(0)),
            ('\'', TyKind::Char) => Some(PatKind::Int(unescape(lexeme, '\'')?.chars().next()? as u128)),
            ('"', TyKind::Str) => Some(PatKind::Str(unescape(lexeme, '"')?.into())),
            ('-' | '0'..='9' | 'b', TyKind::Int(i)) => {
                let (value, suffix) = parse_int(lexeme.trim_start_matches('-').trim_start()).or_else(|| {
                    self.report("TYP-12", n, format!("`{lexeme}` is larger than every integer type"), None);
                    None
                })?;
                let negative = lexeme.starts_with('-');
                let fits = if negative { value <= i.min().unsigned_abs() } else { value <= i.max() };
                if !fits || suffix.is_some_and(|s| s != *i) {
                    self.report("TYP-12", n, format!("`{lexeme}` is not a value of `{i}`"), None);
                    return None;
                }
                Some(PatKind::Int(if negative { i.wrap(value.wrapping_neg()) } else { value }))
            }
            _ => {
                self.wrong(n, ty);
                None
            }
        }
    }

    fn named(&mut self, path: &[String], n: &Node) -> Named {
        let names: Vec<&str> = path.iter().map(String::as_str).collect();
        let (res, used) = if names[0] == "Self" {
            match self.sc.self_ty.map(|t| self.kind(t)).as_deref() {
                Some(TyKind::Adt(d, _)) => (Res::Def(*d), 1),
                _ => return Named::Nothing,
            }
        } else {
            match self.cx.resolve(self.module(), &names) {
                Some(found) => found,
                None => {
                    // A first name that is missing has its own message, or its declaration has a mistake.
                    if names.len() > 1 && self.cx.resolve(self.module(), &names[..1]).is_some() {
                        self.report("MOD-8", n, format!("nothing is named `{}`", names.join(".")), None);
                    }
                    return Named::Nothing;
                }
            }
        };
        let rest = &names[used..];
        let text = names.join(".");
        let def = match res {
            Res::Def(d) => d,
            Res::Prim(t) if rest.len() == 1 => match builtin::constant(self.cx, t, rest[0]) {
                Some((ExprKind::Int(v), ty)) => return Named::Const(v, ty),
                _ => {
                    self.report("SYN-40", n, format!("`{text}` cannot be matched"), None);
                    return Named::Nothing;
                }
            },
            _ => {
                self.report("SYN-40", n, format!("`{text}` is neither a variant, a struct nor a constant"), None);
                return Named::Nothing;
            }
        };
        let def = self.unalias(def);
        match (self.cx.def(def).kind, rest) {
            (DefKind::Struct, []) => Named::Struct(def),
            (DefKind::Enum, [v]) => match self.cx.variants(def).iter().position(|x| x.name == *v) {
                Some(i) => Named::Variant(def, i as u32),
                None => {
                    let known: Vec<String> = self.cx.variants(def).iter().map(|v| v.name.clone()).collect();
                    let hint = format!("its variants are {}", known.join(", "));
                    self.report("TYP-16", n, format!("`{}` has no variant `{v}`", self.cx.def(def).name), Some(hint));
                    Named::Nothing
                }
            },
            (DefKind::Const, []) => match self.constant(def) {
                Some(v) => Named::Const(v, self.cx.const_type(def)),
                None => {
                    self.report(UNSUPPORTED, n, "this compiler matches only constants that are written as a literal or a simple calculation", None);
                    Named::Nothing
                }
            },
            _ => {
                self.report("SYN-40", n, format!("`{text}` is neither a variant, a struct nor a constant"), None);
                Named::Nothing
            }
        }
    }
    fn unalias(&self, d: DefId) -> DefId {
        if self.cx.def(d).kind != DefKind::Alias {
            return d;
        }
        let value = self.cx.def(d).node.node(f::TYPE_ALIAS_VALUE).map(|v| self.cx.lower(v, &self.cx.scope(d)));
        match value.map(|t| self.kind(t)).as_deref() {
            Some(TyKind::Adt(x, _)) => *x,
            _ => d,
        }
    }
    /// The value of a constant, if it is one that types can use.
    fn constant(&self, d: DefId) -> Option<u128> {
        let v = self.cx.def(d).node.node(f::CONST_VALUE)?;
        match v.kind {
            K::LitChar => unescape(v.text(f::LIT_CHAR_VALUE)?, '\'')?.chars().next().map(|c| c as u128),
            K::Unary if v.word(f::UNARY_OP) == Some("neg") => {
                let (value, _) = parse_int(v.node(f::UNARY_OPERAND)?.text(f::LIT_INT_VALUE).filter(|_| v.node(f::UNARY_OPERAND).is_some_and(|x| x.kind == K::LitInt))?)?;
                Some(value.wrapping_neg())
            }
            K::LitInt | K::Name | K::Binary => match self.cx.const_expr(v, &self.cx.scope(d)) {
                Const::Value(v) => Some(v as u128),
                _ => None,
            },
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn sub_patterns(
        &mut self,
        n: &'a Node,
        d: DefId,
        i: u32,
        args: &[Arg],
        mode: Mode,
        bound: &mut Vec<(&'a str, LocalId)>,
        earlier: &[(&'a str, LocalId)],
    ) -> Vec<(u32, Pat)> {
        let positional = self.cx.variants(d)[i as usize].positional;
        let fields = self.cx.fields(d, i, args);
        let home = self.cx.def(d).module;
        let subs = n.list(f::PAT_CTOR_SUBS);
        let open = subs.last().is_some_and(|s| s.kind == K::PatRest);
        let listed = &subs[..subs.len() - open as usize];
        let mut out = Vec::new();
        let mut next = 0;
        // `E.unknown(n)` for a field that has another name: what is meant by position. No name may be that of
        // another field.
        let own = |k: usize, s: &Node| s.kind == K::PatBind && s.text(f::PAT_BIND_NAME) == Some(fields[k].name.as_str());
        let foreign = |s: &Node| s.kind != K::PatField && !(s.kind == K::PatBind && fields.iter().any(|x| Some(x.name.as_str()) == s.text(f::PAT_BIND_NAME)));
        let count = if open { listed.len() <= fields.len() } else { listed.len() == fields.len() };
        let parts = || listed.iter().enumerate();
        let mut by_position = false;
        if !positional && count && parts().any(|(_, s)| foreign(s)) && parts().all(|(k, s)| own(k, s) || foreign(s)) {
            let shown = |s: &Node, k: usize| if own(k, s) { fields[k].name.clone() } else { format!("{}: {}", fields[k].name, short(s)) };
            let replace = parts().filter(|(k, s)| !own(*k, s)).map(|(k, s)| Replacement { start: s.span.start as usize, end: s.span.start as usize, text: format!("{}: ", fields[k].name) }).collect();
            let mut all: Vec<String> = parts().map(|(k, s)| shown(s, k)).collect();
            all.extend(open.then(|| "..".to_string()));
            let fix = Fix { title: "write the names of the fields".into(), grade: Grade::Auto, replace };
            self.report_fixed("SYN-43", n, "the fields here have names, and are matched by them".to_string(), Some(format!("write `{}`", all.join(", "))), vec![fix]);
            by_position = true;
        }
        for s in listed {
            let (name, value) = match s.kind {
                _ if by_position => (Some(fields[next].name.as_str()), Some(s)),
                K::PatField => (s.text(f::PAT_FIELD_NAME), s.node(f::PAT_FIELD_VALUE)),
                K::PatBind if !positional => (s.text(f::PAT_BIND_NAME), Some(s)),
                _ => (None, Some(s)),
            };
            let Some(value) = value else { continue };
            let at = match name {
                _ if positional && name.is_none() => Some(next).filter(|k| *k < fields.len()),
                Some(name) if !positional => match fields.iter().position(|x| x.name == name) {
                    Some(k) if k < next => {
                        self.report("SYN-43", s, "fields are listed in the order in which they are declared", None);
                        Some(k)
                    }
                    k => k,
                },
                _ => {
                    let hint = if positional { "this payload is matched by position" } else { "fields are matched by name: `field: pattern`" };
                    self.report("SYN-43", s, "this does not fit the payload", Some(hint.into()));
                    self.poison(value, bound, earlier);
                    continue;
                }
            };
            let Some(k) = at else {
                let names: Vec<&str> = fields.iter().map(|x| x.name.as_str()).collect();
                let hint = if positional { format!("it holds {} value{}", fields.len(), crate::check::plural(fields.len())) } else { format!("its fields are {}", names.join(", ")) };
                self.report("SYN-43", s, format!("`{}` has no {}", self.cx.variants(d)[i as usize].name, name.map_or("more values".into(), |x| format!("field `{x}`"))), Some(hint));
                self.poison(value, bound, earlier);
                continue;
            };
            next = k + 1;
            if !self.cx.sees_field(&fields[k], home, self.module()) {
                self.report("MOD-12", s, format!("the field `{}` is private to its module", fields[k].name), None);
            }
            let ty = self.cx.norm(fields[k].ty, &self.env);
            let sub = self.pattern_in(value, ty, mode, bound, earlier);
            let layout = self.cx.layout(d);
            if let Some(Layout::Packed | Layout::Bits(_)) = layout
                && self.borrows(&sub, layout != Some(Layout::Packed)) {
                    let (code, what) = if layout == Some(Layout::Packed) { ("MEM-35", "a packed struct") } else { ("MEM-36", "a bit layout") };
                    let hint = "a pattern borrows what it matches behind a borrow; read the field by its name instead";
                    self.report(code, s, format!("a field of {what} cannot be borrowed"), Some(hint.into()));
                }
            out.push((k as u32, sub));
        }
        let missing: Vec<&str> = (0..fields.len() as u32).filter(|k| !out.iter().any(|x| x.0 == *k)).map(|k| fields[k as usize].name.as_str()).filter(|x| *x != "_").collect();
        if !open && !missing.is_empty() {
            let what = if positional { format!("this matches {} of its {} values", out.len(), fields.len()) } else { format!("this leaves out {}", missing.join(", ")) };
            self.report("SYN-43", n, what, Some("end the pattern with `..` to ignore the rest".into()));
        }
        if !open && fields.iter().any(|x| !self.cx.sees_field(x, home, self.module())) {
            self.report("MOD-12", n, format!("`{}` has private fields, so only its own module can take it apart", self.cx.def(d).name), None);
        }
        out
    }

    /// Whether a pattern for a field borrows a part of it, and that has no address or needs an alignment.
    fn borrows(&self, p: &Pat, always: bool) -> bool {
        match &p.kind {
            PatKind::Bind(_, Mode::Ref | Mode::RefMut) => match &*self.kind(self.plain(p.ty)) {
                TyKind::Ref(e) | TyKind::RefMut(e) => always || self.aligned(*e),
                _ => false,
            },
            PatKind::Variant(_, _, parts) => parts.iter().any(|x| self.borrows(&x.1, always)),
            PatKind::Tuple(parts) | PatKind::Or(parts) => parts.iter().any(|x| self.borrows(x, always)),
            _ => false,
        }
    }

    // ---- coverage ----

    fn row(&self, p: &Pat) -> Row {
        match &p.kind {
            PatKind::Error | PatKind::Wild | PatKind::Bind(..) => Row::Any,
            PatKind::Deref(p) => self.row(p),
            PatKind::Tuple(e) => Row::Case(None, 0, 1, e.iter().map(|p| self.row(p)).collect()),
            PatKind::Variant(d, i, fields) => {
                let variants = self.cx.variants(*d);
                let mut parts = vec![Row::Any; variants[*i as usize].fields.len()];
                for (k, p) in fields {
                    parts[*k as usize] = self.row(p);
                }
                Row::Case(Some(*d), *i, variants.len() as u32, parts)
            }
            PatKind::Int(v) => match self.domain(p.ty) {
                Some(d) => Row::Range(d.order(*v), d.order(*v), d),
                None => Row::Case(None, *v as u32, 2, Vec::new()), // a bool
            },
            PatKind::Range(a, b) => match self.domain(p.ty) {
                Some(d) => Row::Range(d.order(*a), d.order(*b), d),
                None => Row::Any,
            },
            PatKind::Str(s) => Row::Str(s.clone()),
            PatKind::Or(alts) => Row::Or(alts.iter().map(|p| self.row(p)).collect()),
        }
    }
    fn domain(&self, t: Ty) -> Option<Domain> {
        match &*self.kind(t) {
            TyKind::Int(i) => Some(Domain { min: i.min(), size: i.max().wrapping_sub(i.min() as u128), is_char: false }),
            TyKind::Char => Some(Domain { min: 0, size: char::MAX as u128, is_char: true }),
            _ => None,
        }
    }

    fn has_no_values(&self, t: Ty) -> bool {
        match &*self.kind(self.plain(t)) {
            TyKind::Never | TyKind::Error => true,
            TyKind::Adt(d, _) => self.cx.def(*d).kind == DefKind::Enum && self.cx.variants(*d).is_empty(),
            _ => false,
        }
    }

    pub fn exhaustive(&self, t: Ty, arms: &[Arm], n: &Node) {
        let mut rows: Vec<Vec<Row>> = Vec::new();
        let mut sound = !self.cx.types.has_error(t);
        for a in arms {
            sound &= !has_error(&a.pat);
        }
        if !sound {
            return;
        }
        for (i, a) in arms.iter().enumerate() {
            let row = vec![self.row(&a.pat)];
            if self.useful(&rows, &row).is_none() {
                let node = &n.list(f::MATCH_ARMS)[i];
                self.report("TYP-50", node, "this arm never matches, because the arms above it cover every value that it would", None);
                return;
            }
            if a.guard.is_none() {
                rows.push(row);
            }
        }
        if arms.is_empty() && self.has_no_values(t) {
            return;
        }
        if let Some(w) = self.useful(&rows, &[Row::Any]) {
            let guarded = arms.iter().any(|a| a.guard.is_some());
            let hint = if guarded { "a guard may be false, so an arm with a guard covers nothing for certain" } else { "add an arm for it, or `_` for everything that is left" };
            self.report("TYP-50", n, format!("no arm matches `{}`", w[0]), Some(hint.into()));
        }
    }

    /// A test for a pattern that every value matches is a mistake.
    pub fn chooses(&self, p: &Pat, n: &Node) {
        if !has_error(p) && !self.cx.types.has_error(p.ty) && self.useful(&[vec![self.row(p)]], &[Row::Any]).is_none() {
            self.report("TYP-50", n, format!("every value matches `{}`, so this is always `true`", short(n)), None);
        }
    }

    pub fn irrefutable(&self, p: &Pat, n: &Node) {
        if has_error(p) || self.cx.types.has_error(p.ty) {
            return;
        }
        if let Some(w) = self.useful(&[vec![self.row(p)]], &[Row::Any]) {
            let hint = "use `match`, which says what happens with every value";
            self.report("TYP-50", n, format!("`{}` does not match every value: `{}` is left out", short(n), w[0]), Some(hint.into()));
        }
    }

    /// A value that `q` matches and no row does, written as a pattern.
    fn useful(&self, rows: &[Vec<Row>], q: &[Row]) -> Option<Vec<String>> {
        let Some((first, rest)) = q.split_first() else { return if rows.is_empty() { Some(Vec::new()) } else { None } };
        // Alternatives in the rows become rows of their own.
        let mut flat: Vec<Vec<Row>> = Vec::new();
        for r in rows {
            spread(r, &mut flat);
        }
        let with = |w: String, mut rest: Vec<String>| {
            rest.insert(0, w);
            rest
        };
        let default = || -> Vec<Vec<Row>> { flat.iter().filter(|r| matches!(r[0], Row::Any)).map(|r| r[1..].to_vec()).collect() };
        let case = |d: Option<DefId>, i: u32, parts: &[Row]| -> Option<Vec<String>> {
            let mut inner = Vec::new();
            for r in &flat {
                match &r[0] {
                    Row::Any => inner.push(std::iter::repeat_n(Row::Any, parts.len()).chain(r[1..].iter().cloned()).collect()),
                    Row::Case(_, j, _, p) if *j == i => inner.push(p.iter().chain(&r[1..]).cloned().collect()),
                    _ => {}
                }
            }
            let asked: Vec<Row> = parts.iter().chain(rest).cloned().collect();
            let mut w = self.useful(&inner, &asked)?;
            let tail = w.split_off(parts.len());
            Some(with(self.case_text(d, i, &w), tail))
        };
        match first {
            Row::Or(alts) => alts.iter().find_map(|a| {
                let q: Vec<Row> = std::iter::once(a.clone()).chain(rest.iter().cloned()).collect();
                self.useful(rows, &q)
            }),
            Row::Case(d, i, _, parts) => case(*d, *i, parts),
            Row::Str(s) => {
                let inner: Vec<Vec<Row>> = flat.iter().filter(|r| matches!(&r[0], Row::Any) || matches!(&r[0], Row::Str(x) if x == s)).map(|r| r[1..].to_vec()).collect();
                Some(with(format!("{s:?}"), self.useful(&inner, rest)?))
            }
            Row::Range(lo, hi, d) => self.useful_range(&flat, (*lo, *hi), d, rest),
            Row::Any => {
                if let Some(Row::Range(_, _, d)) = flat.iter().map(|r| &r[0]).find(|r| matches!(r, Row::Range(..))) {
                    return self.useful_range(&flat, (0, d.size), d, rest);
                }
                let mut present: Vec<(Option<DefId>, u32, u32, usize)> = Vec::new();
                for r in &flat {
                    if let Row::Case(d, i, count, parts) = &r[0]
                        && !present.iter().any(|p| p.1 == *i) {
                            present.push((*d, *i, *count, parts.len()));
                        }
                }
                let absent = present.first().and_then(|p| (0..p.2).find(|i| !present.iter().any(|q| q.1 == *i)).map(|i| (p.0, i)));
                if (present.is_empty() || absent.is_some())
                    && let Some(w) = self.useful(&default(), rest) {
                        let text = match absent {
                            Some((Some(d), i)) => {
                                let parts = vec!["_".to_string(); self.cx.variants(d)[i as usize].fields.len()];
                                self.case_text(Some(d), i, &parts)
                            }
                            Some((None, i)) => self.case_text(None, i, &[]),
                            None => "_".into(),
                        };
                        return Some(with(text, w));
                    }
                present.into_iter().find_map(|(d, i, _, parts)| case(d, i, &vec![Row::Any; parts]))
            }
        }
    }

    /// Splits a range of numbers where the rows' ranges start and end, and looks at each part.
    fn useful_range(&self, flat: &[Vec<Row>], (lo, hi): (u128, u128), d: &Domain, rest: &[Row]) -> Option<Vec<String>> {
        let mut starts = vec![lo];
        for r in flat {
            if let Row::Range(a, b, _) = &r[0] {
                starts.extend([Some(*a), b.checked_add(1)].into_iter().flatten().filter(|x| *x > lo && *x <= hi));
            }
        }
        starts.sort_unstable();
        starts.dedup();
        starts.into_iter().find_map(|v| {
            let inner: Vec<Vec<Row>> = flat.iter().filter(|r| match &r[0] { Row::Any => true, Row::Range(a, b, _) => *a <= v && v <= *b, _ => false }).map(|r| r[1..].to_vec()).collect();
            let mut w = self.useful(&inner, rest)?;
            w.insert(0, d.text(v));
            Some(w)
        })
    }

    fn case_text(&self, d: Option<DefId>, i: u32, parts: &[String]) -> String {
        let Some(d) = d else {
            return if parts.is_empty() { (i == 1).to_string() } else { format!("({})", parts.join(", ")) };
        };
        let def = self.cx.def(d);
        let v = &self.cx.variants(d)[i as usize];
        let name = if def.kind == DefKind::Enum { format!("{}.{}", def.name, v.name) } else { def.name.to_string() };
        if parts.is_empty() {
            return name;
        }
        if parts.iter().all(|p| p == "_") {
            return format!("{name}(..)");
        }
        let shown: Vec<String> = parts.iter().zip(&v.fields).map(|(p, x)| if v.positional { p.clone() } else { format!("{}: {p}", x.name) }).collect();
        format!("{name}({})", shown.join(", "))
    }
}

/// A pattern as coverage sees it.
#[derive(Clone, Debug)]
enum Row {
    Any,
    /// The case `1` of `2`, with its parts. A tuple is the only case of its type, and a `bool` is one
    /// of two.
    Case(Option<DefId>, u32, u32, Vec<Row>),
    /// Numbers by their distance from the smallest one, both ends included.
    Range(u128, u128, Domain),
    Str(Rc<str>),
    Or(Vec<Row>),
}

#[derive(Clone, Debug)]
struct Domain {
    min: i128,
    size: u128,
    is_char: bool,
}

impl Domain {
    fn order(&self, v: u128) -> u128 {
        v.wrapping_sub(self.min as u128)
    }
    fn text(&self, order: u128) -> String {
        let v = order.wrapping_add(self.min as u128);
        match char::from_u32(v as u32) {
            Some(c) if self.is_char => format!("{c:?}"),
            _ if self.min < 0 => (v as i128).to_string(),
            _ => v.to_string(),
        }
    }
}

fn spread(r: &[Row], out: &mut Vec<Vec<Row>>) {
    match &r[0] {
        Row::Or(alts) => {
            for a in alts {
                let row: Vec<Row> = std::iter::once(a.clone()).chain(r[1..].iter().cloned()).collect();
                spread(&row, out);
            }
        }
        _ => out.push(r.to_vec()),
    }
}

fn has_error(p: &Pat) -> bool {
    match &p.kind {
        PatKind::Error => true,
        PatKind::Deref(p) => has_error(p),
        PatKind::Tuple(e) | PatKind::Or(e) => e.iter().any(has_error),
        PatKind::Variant(_, _, fields) => fields.iter().any(|x| has_error(&x.1)),
        _ => false,
    }
}
