//! Expressions, other than calls.

use crate::check::{says_more, short, Fcx, Frame, Handling, Hole};
use crate::cx::*;
use crate::hir::*;
use crate::ty::*;
use opoka_syntax::tree::says_its_type;
use opoka_diag::{Fix, Grade, Replacement};
use opoka_syntax::print::print_flat;
use opoka_tree::{field as f, Kind as K, Node};

impl<'c, 'a> Fcx<'c, 'a> {
    /// Checks an expression. `want` is the type that its position expects, which literals and
    /// generic calls take up; the caller compares the type of the result with it (TYP-46).
    pub fn expr(&mut self, n: &'a Node, want: Option<Ty>) -> Expr {
        let e = match self.ready.take() {
            Some((of, e)) if std::ptr::eq(of, n) => return e,
            other => {
                self.ready = other;
                self.expr_of(n, want)
            }
        };
        if self.cx.wanted.get() == Some((self.module(), n.span)) && !self.cx.types.has_error(e.ty) {
            self.cx.seen.set(Some((e.ty, self.owner)));
        }
        e
    }
    fn expr_of(&mut self, n: &'a Node, want: Option<Ty>) -> Expr {
        let want = want.filter(|t| *self.kind(*t) != TyKind::Error);
        match n.kind {
            K::LitInt => self.int(n, n, false, want),
            K::LitFloat => {
                let lexeme = n.text(f::LIT_FLOAT_VALUE).unwrap_or("");
                let (digits, suffix) = lexeme.split_once("_f").map_or((lexeme, None), |(d, s)| (d, s.parse::<u8>().ok()));
                let expected = want.and_then(|t| if let TyKind::Float(b) = *self.kind(self.plain(t)) { Some(b) } else { None });
                let ty = self.cx.types.mk(TyKind::Float(suffix.or(expected).unwrap_or(64)));
                let digits: String = digits.chars().filter(|c| *c != '_').collect();
                self.mk(ExprKind::Float(digits.parse().unwrap_or(0.0)), ty, n)
            }
            K::LitBool => self.mk(ExprKind::Int(n.flag(f::LIT_BOOL_VALUE) as u128), self.cx.types.bool(), n),
            K::LitChar => {
                let c = unescape(n.text(f::LIT_CHAR_VALUE).unwrap_or(""), '\'').and_then(|s| s.chars().next()).unwrap_or('\0');
                self.mk(ExprKind::Int(c as u128), self.cx.types.mk(TyKind::Char), n)
            }
            K::LitStr => {
                let s = unescape(n.text(f::LIT_STR_VALUE).unwrap_or(""), '"').unwrap_or_default();
                let str_ = self.cx.types.mk(TyKind::Str);
                self.mk(ExprKind::Str(s.into()), self.cx.types.mk(TyKind::Static(str_)), n)
            }
            K::LitBytes => {
                let bytes = unescape_bytes(n.text(f::LIT_BYTES_VALUE).unwrap_or(""));
                let span = self.cx.types.mk(TyKind::Span(self.cx.types.int(Int::U(8))));
                self.mk(ExprKind::Bytes(bytes.into()), self.cx.types.mk(TyKind::Static(span)), n)
            }
            K::LitCstr => {
                // The bytes, and the zero that C looks for.
                let text = n.text(f::LIT_CSTR_VALUE).and_then(|t| t.strip_prefix('c'));
                let mut bytes = text.and_then(|t| unescape(t, '"')).unwrap_or_default().into_bytes();
                bytes.push(0);
                let span = self.cx.types.mk(TyKind::Span(self.cx.types.int(Int::U(8))));
                let Some(d) = self.cx.lang("CStr") else { return self.error(n) };
                let bytes = self.mk(ExprKind::Bytes(bytes.into()), span, n);
                let own = self.cx.types.mk(TyKind::Adt(d, Vec::new()));
                self.mk(ExprKind::New(d, 0, Vec::new(), vec![(0, bytes)]), self.cx.types.mk(TyKind::Static(own)), n)
            }
            K::Fstring => self.fstring(n),
            K::Name | K::Dot => self.path_or_field(n, want),
            K::Call => self.call(n, want),
            K::Index => self.index(n, want),
            K::Unary => self.unary(n, want),
            K::Binary => self.binary(n, want),
            K::Cond => self.cond(n, want),
            K::Is => self.is(n),
            K::Orelse => self.orelse(n, want),
            K::Catch => self.catch(n, want),
            K::Closure => self.closure(n),
            K::Array => self.array(n, want),
            K::ArrayRepeat => self.repeat(n, want),
            K::Tuple => {
                let elems = n.list(f::TUPLE_ELEMS);
                let wants = want.and_then(|t| if let TyKind::Tuple(e) = &*self.kind(self.plain(t)) { Some(e.clone()) } else { None });
                let elems: Vec<Expr> = elems.iter().enumerate().map(|(i, e)| self.expr(e, wants.as_ref().and_then(|w| w.get(i)).copied())).collect();
                let elems = self.settle(elems, wants, n.list(f::TUPLE_ELEMS));
                let ty = self.cx.types.mk(TyKind::Tuple(elems.iter().map(|e| e.ty).collect()));
                self.mk(ExprKind::Tuple(elems), ty, n)
            }
            K::Todo => {
                let note = n.text(f::TODO_NOTE).and_then(|s| unescape(s, '"'));
                let fr = self.here();
                let names = fr.scopes.iter().flatten().map(|(name, l)| (name.to_string(), fr.locals[*l as usize].ty)).collect();
                let effects = fr.allowed.clone().unwrap_or_else(|| Effects::of(TRAP));
                self.holes.push(Hole { module: self.module(), span: n.span, note: note.clone(), expected: want, effects, names });
                self.mk(ExprKind::Todo(note), self.cx.types.never(), n)
            }
            K::CtlFail | K::CtlReturn | K::CtlBreak | K::CtlContinue => match self.jump(n) {
                Some(kind) => self.mk(ExprKind::Jump(Box::new(Stmt { kind, span: n.span })), self.cx.types.never(), n),
                None => self.error(n),
            },
            _ => self.error(n),
        }
    }

    /// Elements with the coercions that their expected types allow.
    fn settle(&mut self, elems: Vec<Expr>, wants: Option<Vec<Ty>>, nodes: &[Node]) -> Vec<Expr> {
        let Some(wants) = wants.filter(|w| w.len() == elems.len()) else { return elems };
        let can = |me: &Self, e: &Expr, t: Ty| e.ty != t && !me.cx.types.has_error(t);
        elems.into_iter().zip(wants).zip(nodes).map(|((e, t), n)| if can(self, &e, t) { self.coerce(e, t, n) } else { e }).collect()
    }

    /// An integer literal, `negative` if a `-` comes before it.
    pub fn int(&mut self, n: &Node, whole: &Node, negative: bool, want: Option<Ty>) -> Expr {
        let lexeme = n.text(f::LIT_INT_VALUE).unwrap_or("");
        // Next to a borrow of a number, which is reported, the literal is a number of that type.
        let expected = want.map(|t| self.plain(t)).map(|t| match &*self.kind(t) {
            TyKind::Ref(x) | TyKind::RefMut(x) => self.plain(*x),
            _ => t,
        });
        if let (Some(t), false) = (expected, says_its_type(lexeme))
            && matches!(*self.kind(t), TyKind::Float(_)) {
                self.report("TYP-12", whole, format!("`{lexeme}` is an integer, and `{}` is expected here", self.show(t)), Some(format!("write `{lexeme}.0`")));
                return self.error(whole);
            }
        let expected = expected.and_then(|t| if let TyKind::Int(i) = *self.kind(t) { Some(i) } else { None });
        let Some((value, suffix)) = parse_int(lexeme) else {
            // The check of the literals has said that it fits no type (LEX-10).
            return self.error(whole);
        };
        let i = suffix.or(expected).unwrap_or(Int::I(64));
        let ty = self.cx.types.int(i);
        let fits = if negative { value <= i.min().unsigned_abs() } else { value <= i.max() };
        if !fits {
            let sign = if negative { "-" } else { "" };
            let hint = match i.signed() {
                _ if negative && !i.signed() => format!("`{i}` holds no negative numbers"),
                _ => format!("`{i}` holds {} to {}", i.min(), i.max()),
            };
            self.report("TYP-12", whole, format!("`{sign}{lexeme}` does not fit `{i}`"), Some(hint));
            return self.mk(ExprKind::Error, ty, whole);
        }
        let value = if negative { i.wrap(value.wrapping_neg()) } else { value };
        self.mk(ExprKind::Int(value), ty, whole)
    }

    /// Whether an expression would take up an expected type, and has only a default without one.
    pub fn soft(&self, n: &Node) -> bool {
        match n.kind {
            K::LitInt => !says_its_type(n.text(f::LIT_INT_VALUE).unwrap_or("")),
            K::LitFloat => !n.text(f::LIT_FLOAT_VALUE).unwrap_or("").contains('f'),
            K::Unary => matches!(n.word(f::UNARY_OP), Some("neg" | "bitnot")) && n.node(f::UNARY_OPERAND).is_some_and(|e| self.soft(e)),
            K::Binary => {
                let compares = matches!(n.word(f::BINARY_OP), Some("eq" | "ne" | "lt" | "le" | "gt" | "ge" | "and" | "or"));
                !compares && [f::BINARY_LHS, f::BINARY_RHS].iter().all(|x| n.node(*x).is_some_and(|e| self.soft(e)))
            }
            K::Cond => [f::COND_THEN, f::COND_ELSE].iter().all(|x| n.node(*x).is_some_and(|e| self.soft(e))),
            K::Array => n.list(f::ARRAY_ELEMS).iter().all(|e| self.soft(e)),
            K::ArrayRepeat => n.node(f::ARRAY_REPEAT_VALUE).is_some_and(|e| self.soft(e)),
            K::Tuple => n.list(f::TUPLE_ELEMS).iter().any(|e| self.soft(e)),
            K::Todo => true,
            K::Dot => n.node(f::DOT_BASE).is_some_and(|b| self.open(b)),
            K::Call => {
                let Some(callee) = n.node(f::CALL_CALLEE) else { return false };
                let args = || n.list(f::CALL_ARGS).iter().filter_map(|a| a.node(f::ARG_VALUE)).all(|e| self.soft(e));
                match callee.kind {
                    K::Name => self.open(callee) && args(),
                    K::Dot => callee.node(f::DOT_BASE).is_some_and(|b| self.open(b) && args() || b.kind != K::Name && self.soft(b)),
                    _ => false,
                }
            }
            _ => false,
        }
    }
    /// Whether a name is of a generic item, written without arguments.
    fn open(&self, n: &Node) -> bool {
        let Some(name) = (if n.kind == K::Name { n.text(f::NAME_NAME) } else { None }) else { return false };
        if self.lookup(name).is_some() {
            return false;
        }
        matches!(self.cx.resolve(self.module(), &[name]), Some((Res::Def(d), 1)) if self.cx.generics(d).params.len() > (self.cx.def(d).kind == DefKind::Trait) as usize)
    }

    /// Two operands of one type. The one that has a type of its own gives it to the other.
    fn pair(&mut self, l: &'a Node, r: &'a Node, want: Option<Ty>, compared: bool) -> (Expr, Expr) {
        // What is compared with something `static` need not be so.
        let like = |me: &Self, t: Ty| {
            // What never gives a value says nothing about the other one.
            if *me.kind(t) == TyKind::Never {
                return want;
            }
            let known = want.filter(|w| *w != t && !me.cx.types.has_error(*w) && me.cx.looser(*w) == me.cx.looser(t));
            Some(if compared { me.cx.looser(t) } else { known.unwrap_or(t) })
        };
        if self.soft(l) && !self.soft(r) {
            let b = self.expr(r, want);
            let a = self.expr(l, like(self, b.ty));
            (a, b)
        } else {
            let a = self.expr(l, want);
            let b = self.expr(r, like(self, a.ty));
            (a, b)
        }
    }

    // ---- fields and indexes ----

    /// An expression that is a place, to be assigned. Writing a field of a union is safe (TYP-17).
    pub fn place(&mut self, n: &'a Node) -> Expr {
        if n.kind == K::Dot && self.value_base(n) {
            let base = n.node(f::DOT_BASE).expect("a dot has a base");
            let b = self.place(base);
            return self.field(b, n, true);
        }
        self.expr(n, None)
    }
    /// Whether a dot selects from a value, not from a module or a type.
    fn value_base(&mut self, n: &'a Node) -> bool {
        n.node(f::DOT_BASE).is_some_and(|b| matches!(self.head(b, true), crate::call::Head::Value))
    }

    /// Whether one of these types has a field with a name that can be used here.
    fn has_open_field(&self, steps: &[(Ty, crate::call::Step)], name: &str) -> bool {
        for (t, _) in steps {
            if let TyKind::Adt(d, args) = &*self.kind(*t)
                && self.cx.def(*d).kind != DefKind::Enum
                && self.cx.fields(*d, 0, args).iter().any(|x| x.name == name && self.cx.sees_field(x, self.cx.def(*d).module, self.module()))
            {
                return true;
            }
        }
        false
    }

    /// `b.name` for a field or a tuple element.
    pub fn field(&mut self, b: Expr, n: &'a Node, writing: bool) -> Expr {
        let name = n.text(f::DOT_MEMBER).unwrap_or("");
        if self.is_error(&b) {
            return self.error(n);
        }
        let steps = self.derefs(b.ty);
        for (i, (t, _)) in steps.iter().enumerate() {
            match &*self.kind(*t) {
                TyKind::Tuple(e) => {
                    if let Some(ty) = name.parse::<usize>().ok().and_then(|i| e.get(i)) {
                        let b = self.apply(b, &steps[..=i], n);
                        return self.mk(ExprKind::Field(b, name.parse().expect("just parsed")), *ty, n);
                    }
                }
                TyKind::Adt(d, args) if self.cx.def(*d).kind != DefKind::Enum => {
                    let fields = self.cx.fields(*d, 0, args);
                    let Some(k) = fields.iter().position(|x| x.name == name) else { continue };
                    if !self.cx.sees_field(&fields[k], self.cx.def(*d).module, self.module()) {
                        // Behind this one there may be a field that is not private.
                        if self.has_open_field(&steps[i + 1..], name) {
                            continue;
                        }
                        self.report("MOD-12", n, format!("the field `{name}` of `{}` is private to its module", self.show(*t)), None);
                    }
                    if self.cx.def(*d).kind == DefKind::Union && !writing && self.here().unsafe_depth == 0 {
                        self.report("UNS-3", n, "reading a field of a union is unsafe, and is allowed only in an `unsafe` block", None);
                    }
                    let b = self.apply(b, &steps[..=i], n);
                    let ty = self.cx.norm(fields[k].ty, &self.env);
                    return self.mk(ExprKind::Field(b, k as u32), ty, n);
                }
                _ => {}
            }
        }
        self.no_member(b.ty, name, n, "field");
        self.error(n)
    }

    pub fn no_member(&mut self, t: Ty, name: &str, n: &Node, what: &str) {
        if self.cx.may_exist(name) {
            return;
        }
        let shown = self.show(t);
        let steps = self.derefs(t);
        let method = steps.iter().any(|(t, _)| self.find_method(*t, name).is_some());
        if what == "field" && method {
            return self.report("TYP-15", n, format!("`{name}` is a method of `{shown}`, not a field"), Some(format!("call it: `{}()`", short(n))));
        }
        let mut known: Vec<String> = Vec::new();
        for (t, _) in &steps {
            if let TyKind::Adt(d, _) = &*self.kind(*t) {
                match self.cx.def(*d).kind {
                    DefKind::Enum if what == "field" => {
                        return self.report("TYP-16", n, format!("`{shown}` is an enum, which only `match` looks into"), None);
                    }
                    DefKind::Enum => {}
                    _ => known.extend(self.cx.variants(*d)[0].fields.iter().map(|x| x.name.clone())),
                }
            }
        }
        let hint = if what == "field" && !known.is_empty() { Some(format!("its fields are {}", known.join(", "))) } else { None };
        self.report(if what == "field" { "TYP-15" } else { "TYP-48" }, n, format!("`{shown}` has no {what} `{name}`"), hint);
    }

    fn index(&mut self, n: &'a Node, want: Option<Ty>) -> Expr {
        let base = n.node(f::INDEX_BASE).expect("an index has a base");
        let head = self.head(base, true);
        if !self.has_value(&head) {
            return self.path_or_field(n, want);
        }
        let b = self.expr(base, None);
        let args = n.list(f::INDEX_ARGS);
        let Some(arg) = args[0].node(f::ARG_VALUE).filter(|_| args.len() == 1) else {
            self.report("TYP-38", n, "an index is one number or one range", None);
            return self.error(n);
        };
        if self.is_error(&b) {
            self.expr(arg, None);
            return self.error(n);
        }
        let usize_ = self.cx.types.usize();
        let ranged = self.cx.lang("Range").map(|d| self.cx.types.mk(TyKind::Adt(d, vec![Arg::Ty(usize_)])));
        let is_range = arg.kind == K::Binary && matches!(arg.word(f::BINARY_OP), Some("range" | "range_incl"));
        let i = self.expr(arg, if is_range { ranged } else { Some(usize_) });
        let slices = matches!(&*self.kind(self.plain(i.ty)), TyKind::Adt(d, _) if self.cx.is_lang(*d, "Range"));
        let i = self.coerce(i, if slices { ranged.unwrap_or(usize_) } else { usize_ }, arg);
        let steps = self.derefs(b.ty);
        for (k, (t, _)) in steps.iter().enumerate() {
            let element = match &*self.kind(*t) {
                TyKind::Array(e, _) if !slices => *e,
                // A part of an array is a view, as if `span()` had been written.
                TyKind::Array(e, _) => {
                    let span = self.cx.types.mk(TyKind::Span(*e));
                    let place = self.apply(b, &steps[..=k], n);
                    let whole = self.borrow(false, place, n);
                    let view = self.mk(ExprKind::Call(Callee::Op(Op::ArraySpan, vec![*t]), vec![whole], None), span, n);
                    self.traps(n, "indexing");
                    return self.mk(ExprKind::Slice(view, i), span, n);
                }
                TyKind::Span(e) | TyKind::SpanMut(e) => *e,
                TyKind::Str if slices => *t,
                TyKind::Str => {
                    self.report("TYP-18", n, "a `str` is indexed with a range, because its characters differ in size", Some(format!("`{}.bytes()` gives its bytes", short(base))));
                    return self.error(n);
                }
                _ => match self.overloaded(*t, slices) {
                    Some((r, at)) => {
                        let b = self.apply(b, &steps[..=k], n);
                        return self.index_call(b, i, r, at, slices, n);
                    }
                    None => continue,
                },
            };
            let b = self.apply(b, &steps[..=k], n);
            match (&*self.kind(*t), self.fixed_number(&i)) {
                // Whether there is such an element is known at once.
                (TyKind::Array(_, Const::Value(count)), Some(at)) if !slices => if at >= *count as u128 {
                    let there = if *count == 0 { "none".into() } else { format!("those from 0 to {}", count - 1) };
                    self.report("TYP-14", n, format!("this array has no element {at}, only {there}"), None);
                    return self.error(n);
                },
                _ => self.traps(n, "indexing"),
            }
            let i = self.written_out(i);
            return if slices { self.mk(ExprKind::Slice(b, i), *t, n) } else { self.mk(ExprKind::Index(b, i), element, n) };
        }
        self.report("TYP-38", n, format!("a `{}` cannot be indexed", self.show(b.ty)), None);
        self.error(n)
    }

    /// The implementation of `Index` or `IndexRange` for a type.
    fn overloaded(&self, t: Ty, slices: bool) -> Option<(TraitRef, DefId)> {
        let def = self.cx.lang(if slices { "IndexRange" } else { "Index" })?;
        let r = TraitRef { def, args: vec![Arg::Ty(t)] };
        self.cx.prove(&r, &self.env)?;
        let &at = self.cx.def(def).members.iter().find(|m| self.cx.def(**m).kind == DefKind::Fn)?;
        Some((r, at))
    }

    /// `x[i]` through `Index`: the place `*x.at(i)`. A range gives a view, which is a value.
    fn index_call(&mut self, b: Expr, i: Expr, r: TraitRef, at: DefId, slices: bool, n: &Node) -> Expr {
        let sig = self.cx.sig(at);
        let ret = self.cx.norm(self.cx.types.subst(sig.ty.ret, &r.args), &self.env);
        let (callee, effects) = self.implementation(r, at, Vec::new());
        self.effect(&effects, n, "indexing");
        let b = self.borrow(false, b, n);
        let call = self.mk(ExprKind::Call(callee, vec![b, i], None), ret, n);
        match &*self.kind(ret) {
            TyKind::Ref(e) if !slices => self.mk(ExprKind::Deref(call), *e, n),
            _ => call,
        }
    }

    /// The exclusive version of a call that `Deref` or `Index` made, if the type has one.
    pub fn exclusive_call(&mut self, call: &Expr, at: &Node) -> Option<Expr> {
        let ExprKind::Call(callee, args, None) = &*call.kind else { return None };
        let owner = match callee {
            Callee::Method(r, ..) => r.def,
            Callee::Fn(m, _) => self.cx.header(self.cx.def(*m).parent?).trait_ref.as_ref()?.def,
            _ => return None,
        };
        let other = if self.cx.is_lang(owner, "Index") { "IndexMut" } else if self.cx.is_lang(owner, "Deref") { "DerefMut" } else { return None };
        let ExprKind::Ref(false, place) = &*args[0].kind else { return None };
        let def = self.cx.lang(other)?;
        let r = TraitRef { def, args: vec![Arg::Ty(place.ty)] };
        if self.cx.prove(&r, &self.env).is_none() {
            let message = format!("`{}` gives shared access only: it does not implement `{other}`", self.show(place.ty));
            self.report("MEM-10", at, message, None);
            return Some(self.error(at));
        }
        let &m = self.cx.def(def).members.iter().find(|m| self.cx.def(**m).kind == DefKind::Fn)?;
        let ret = self.cx.norm(self.cx.types.subst(self.cx.sig(m).ty.ret, &r.args), &self.env);
        let (callee, effects) = self.implementation(r, m, Vec::new());
        self.effect(&effects, at, "this access");
        let mut args = args.clone();
        args[0] = self.borrow(true, place.clone(), at);
        Some(self.mk(ExprKind::Call(callee, args, None), ret, at))
    }

    // ---- operators ----

    fn unary(&mut self, n: &'a Node, want: Option<Ty>) -> Expr {
        let operand = n.node(f::UNARY_OPERAND).expect("a prefix operator has an operand");
        let op = n.word(f::UNARY_OP).unwrap_or("");
        match op {
            "neg" => {
                if operand.kind == K::LitInt {
                    return self.int(operand, n, true, want);
                }
                let e = self.expr(operand, want);
                let t = self.plain(e.ty);
                match (*self.kind(t)).clone() {
                    TyKind::Int(i) if i.signed() => {
                        if let ExprKind::Int(v) = &*e.kind
                            && *v as i128 != i.min() {
                                return self.mk(ExprKind::Int(v.wrapping_neg()), t, n);
                            }
                        self.traps(n, "negating an integer");
                    }
                    TyKind::Float(_) => {}
                    TyKind::Error => return self.error(n),
                    TyKind::Int(_) => {
                        self.report("TYP-6", n, format!("`-` is not defined for `{}`, which holds no negative numbers", self.show(t)), None);
                        return self.error(n);
                    }
                    _ => return self.undefined_operator("-", t, n),
                }
                self.mk(ExprKind::Neg(e), t, n)
            }
            "bitnot" | "not" => {
                let bool_ = self.cx.types.bool();
                let e = self.expr(operand, if op == "not" { Some(bool_) } else { want });
                let t = self.plain(e.ty);
                match (&*self.kind(t), op) {
                    (TyKind::Error, _) => return self.error(n),
                    (TyKind::Never, _) => {}
                    (TyKind::Bool, "not") | (TyKind::Int(_), "bitnot") => {}
                    (TyKind::Int(_), _) => {
                        let hint = format!("`~{0}` inverts the bits, and `{0} == 0` tests for zero", short(operand));
                        self.report("TYP-9", n, format!("`not` takes a `bool`, and this is `{}`", self.show(t)), Some(hint));
                        return self.error(n);
                    }
                    _ => return self.undefined_operator(if op == "not" { "not" } else { "~" }, t, n),
                }
                self.mk(ExprKind::Not(e), t, n)
            }
            "deref" => {
                let e = self.expr(operand, None);
                if self.is_error(&e) {
                    return self.error(n);
                }
                let steps = self.derefs(e.ty);
                if steps.len() < 2 {
                    let hint = matches!(&*self.kind(self.plain(e.ty)), TyKind::Ptr(_) | TyKind::PtrMut(_)).then(|| format!("read it with `{}.read()` in an `unsafe` block", short(operand)));
                    self.report("TYP-38", n, format!("a `{}` cannot be dereferenced", self.show(e.ty)), hint);
                    return self.error(n);
                }
                // What is behind a borrow can be `static`, which the search for members ignores.
                let from = steps[0].0;
                let inner = if let TyKind::Ref(x) | TyKind::RefMut(x) = &*self.kind(from) { Some(*x) } else { self.is_box(from) };
                let e = self.apply(e, &steps[..2], n);
                let ty = inner.map_or(e.ty, |t| self.cx.norm(t, &self.env));
                Expr { ty, ..e }
            }
            "ref" | "ref_mut" => {
                let inner = want.and_then(|t| match &*self.kind(self.plain(t)) {
                    // The operand has a type of its own, and becomes a trait object afterwards.
                    TyKind::Ref(x) | TyKind::RefMut(x) => Some(*x).filter(|x| !matches!(&*self.kind(*x), TyKind::Dyn(..))),
                    _ => None,
                });
                let e = self.expr(operand, inner);
                if self.is_error(&e) {
                    return self.error(n);
                }
                if let (ExprKind::Static(d), "ref") = (&*e.kind, op)
                    && !self.cx.def(*d).node.flag(f::STATIC_MUTABLE) {
                        let r = self.borrow(false, e, n);
                        let ty = self.cx.types.mk(TyKind::Static(r.ty));
                        return Expr { ty, ..r };
                    }
                self.borrow(op == "ref_mut", e, n)
            }
            "try" => {
                self.frame().handling.push(Handling::Try(false));
                let e = self.expr(operand, want);
                let seen = matches!(self.frame().handling.pop(), Some(Handling::Try(true)));
                if !seen && !self.is_error(&e) {
                    self.report("ERR-4", n, "nothing in this `try` can fail", Some("remove the `try`".into()));
                }
                let ty = e.ty;
                self.mk(ExprKind::Try(e), ty, n)
            }
            // The call says itself that it can pause; the word marks where.
            _ => {
                self.frame().awaiting.push(false);
                let e = self.expr(operand, want);
                let seen = self.frame().awaiting.pop().expect("pushed above");
                if !seen && !self.is_error(&e) {
                    self.report("CON-10", n, "nothing in this `await` can suspend", Some("remove the `await`".into()));
                }
                e
            }
        }
    }

    fn undefined_operator(&mut self, op: &str, t: Ty, n: &Node) -> Expr {
        if op == "+" && (*self.kind(t) == TyKind::Str || self.is_string(t)) {
            return self.text_sum(t, n);
        }
        let what = match &*self.kind(t) {
            TyKind::Ref(_) | TyKind::RefMut(_) => Some("use `*` to get the value behind the borrow".to_string()),
            TyKind::Bool if matches!(op, "&" | "|" | "^") => Some("`and` and `or` combine two `bool`s, and `!=` tests whether they differ".into()),
            _ => None,
        };
        let code = if *self.kind(t) == TyKind::Bool { "TYP-9" } else { "TYP-38" };
        self.report(code, n, format!("`{op}` is not defined for `{}`", self.show(t)), what);
        self.error(n)
    }

    /// `a + b` for texts, as an f-string.
    fn text_sum(&mut self, t: Ty, n: &Node) -> Expr {
        let whole = self.sum.unwrap_or(n);
        let mut text = Some(String::new());
        for x in leaves(whole) {
            let part = print_flat(x);
            let part = part.strip_prefix('&').unwrap_or(&part);
            let inside = if x.kind == K::LitStr { part.strip_prefix('"').and_then(|p| p.strip_suffix('"')).map(|p| p.replace('{', "{{").replace('}', "}}")) } else { None };
            let part = inside.or_else(|| (!part.contains(['{', '}', '\n'])).then(|| format!("{{{part}}}")));
            text = text.zip(part).map(|(a, b)| a + &b);
        }
        let (start, end) = (whole.span.start as usize, whole.span.end as usize);
        // In the braces of an f-string, the parts stand in braces of their own. No f-string stands inside of another one.
        let bare = self.interpolated.is_some_and(|x| x.span == whole.span && self.cx.modules[self.module()].text[end..].starts_with('}'));
        let fix = text.filter(|_| whole.kind != K::Assign && (bare || self.interpolated.is_none())).map(|x| {
            let replace = if bare { Replacement { start: start - 1, end: end + 1, text: x } } else { Replacement { start, end, text: format!("String.format(f\"{x}\")") } };
            Fix { title: "write an f-string".into(), grade: Grade::Auto, replace: vec![replace] }
        });
        let hint = "build a `String` with `String.format(f\"{a}{b}\")`, or add to one with `push_str`";
        self.report_fixed("TYP-38", n, format!("`+` is not defined for `{}`", self.show(t)), Some(hint.into()), fix.into_iter().collect());
        self.error(n)
    }

    /// The number that an expression is, if it is a literal or a constant that is one (EFF-5).
    pub fn fixed_number(&self, e: &Expr) -> Option<u128> {
        match &*e.kind {
            ExprKind::Int(v) => Some(*v),
            ExprKind::Const(d, args) if args.is_empty() => self.cx.number(*d).map(u128::from),
            _ => None,
        }
    }

    /// A constant that counts as a literal, as one: what the checker knows about it, the code has to know too.
    pub fn written_out(&self, e: Expr) -> Expr {
        match (&*e.kind, self.fixed_number(&e)) {
            (ExprKind::Const(..), Some(v)) => Expr { kind: Box::new(ExprKind::Int(v)), ..e },
            _ => e,
        }
    }

    /// Checks that an arithmetic, bitwise or shift operator is defined for its operands, and notes
    /// that it can trap. Dividing or shifting by a literal does not, when the literal allows none (EFF-5).
    pub fn arithmetic(&mut self, op: BinOp, e: &Expr, by: &Expr, n: &Node) -> bool {
        let t = self.plain(e.ty);
        let literal = self.fixed_number(by);
        let sign = sign_of(op);
        let bitwise = matches!(op, BinOp::And | BinOp::Or | BinOp::Xor);
        let shift = matches!(op, BinOp::Shl | BinOp::Shr);
        match *self.kind(t) {
            TyKind::Error | TyKind::Never => return false,
            TyKind::Int(_) if bitwise => {}
            // The smallest number divided by -1 is too large.
            TyKind::Int(i) if matches!(op, BinOp::Div | BinOp::Rem) && literal.is_some_and(|v| v != 0 && !(i.signed() && v == u128::MAX)) => {}
            TyKind::Int(i) if shift && literal.is_some_and(|v| v < i.bits() as u128) => {}
            TyKind::Int(_) => {
                let how = match op {
                    BinOp::Div | BinOp::Rem => "which can divide by zero,",
                    BinOp::Shl | BinOp::Shr => "which can shift too far,",
                    _ => "which can overflow,",
                };
                self.traps(n, &format!("`{sign}` on integers, {how}"));
            }
            TyKind::Float(_) if !bitwise && !shift => {}
            _ => {
                self.undefined_operator(sign, t, n);
                return false;
            }
        }
        true
    }

    fn binary(&mut self, n: &'a Node, want: Option<Ty>) -> Expr {
        let outer = self.sum;
        let adds = n.word(f::BINARY_OP) == Some("add");
        // A sum inside of a sum on its left is a part of it.
        self.sum = if !adds { None } else { outer.filter(|s| leaves(s).first().is_some_and(|x| x.span.start == n.span.start)).or(Some(n)) };
        let e = self.operation(n, want);
        self.sum = outer;
        e
    }
    fn operation(&mut self, n: &'a Node, want: Option<Ty>) -> Expr {
        let (l, r) = (n.node(f::BINARY_LHS).expect("a left side"), n.node(f::BINARY_RHS).expect("a right side"));
        let word = n.word(f::BINARY_OP).unwrap_or("");
        let op = match word {
            "and" | "or" => {
                let bool_ = self.cx.types.bool();
                let a = self.check(l, bool_);
                let b = self.check(r, bool_);
                return Expr { never: a.never, ..self.mk(ExprKind::Logic(word == "and", a, b), bool_, n) };
            }
            "range" | "range_incl" => {
                let inner = want.and_then(|t| if let TyKind::Adt(_, args) = &*self.kind(self.plain(t)) { args.first().and_then(Arg::ty) } else { None });
                let (lo, hi) = self.pair(l, r, inner, false);
                if self.is_error(&lo) || self.is_error(&hi) {
                    return self.error(n);
                }
                let t = self.plain(lo.ty);
                let hi = self.coerce(hi, t, r);
                let lo = self.coerce(lo, t, l);
                let ty = self.cx.lang("Range").map_or(self.cx.types.error(), |d| self.cx.types.mk(TyKind::Adt(d, vec![Arg::Ty(t)])));
                return self.mk(ExprKind::Range { lo, hi, inclusive: word == "range_incl" }, ty, n);
            }
            "mul" => BinOp::Mul,
            "div" => BinOp::Div,
            "rem" => BinOp::Rem,
            "add" => BinOp::Add,
            "sub" => BinOp::Sub,
            "bitand" => BinOp::And,
            "bitor" => BinOp::Or,
            "bitxor" => BinOp::Xor,
            "shl" => BinOp::Shl,
            "shr" => BinOp::Shr,
            "eq" => BinOp::Eq,
            "ne" => BinOp::Ne,
            "lt" => BinOp::Lt,
            "le" => BinOp::Le,
            "gt" => BinOp::Gt,
            _ => BinOp::Ge,
        };
        let compares = matches!(op, BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge);
        let shift = matches!(op, BinOp::Shl | BinOp::Shr);
        let (a, b) = if shift && !(self.soft(l) && want.is_none()) {
            let a = self.expr(l, want);
            // The count has a type of its own, unless it is a number without one.
            let b = self.expr(r, self.soft(r).then_some(a.ty));
            (a, b)
        } else {
            self.pair(l, r, if compares { None } else { want }, compares)
        };
        if self.is_error(&a) || self.is_error(&b) {
            return if compares { self.mk(ExprKind::Error, self.cx.types.bool(), n) } else { self.error(n) };
        }
        if compares {
            return self.compare(op, a, b, n);
        }
        let (a, b) = (self.unborrowed(a, l, op), self.unborrowed(b, r, op));
        if let Some(e) = self.calculated(op, &a, &b, n) {
            return e;
        }
        if let Some(method) = self.of_number(op, a.ty) {
            // Every lane is shifted by the same count.
            let b = if shift { self.count(b, self.cx.types.int(Int::U(32)), r) } else { self.coerce(b, a.ty, r) };
            return self.number(method, a, b, n);
        }
        if !self.arithmetic(op, if a.never { &b } else { &a }, &b, n) {
            return self.error(n);
        }
        let b = self.written_out(b);
        let t = self.plain(if a.never { b.ty } else { a.ty });
        let a = self.coerce(a, t, l);
        let b = if shift { self.count(b, t, r) } else { self.coerce(b, t, r) };
        self.mk(ExprKind::Binary(op, a, b), t, n)
    }

    /// How far to shift can be any integer (TYP-6).
    pub(crate) fn count(&mut self, by: Expr, t: Ty, n: &Node) -> Expr {
        let from = self.plain(by.ty);
        if from != self.plain(t) && matches!((&*self.kind(from), &*self.kind(self.plain(t))), (TyKind::Int(_), TyKind::Int(_))) {
            return self.mk(ExprKind::Coerce(Coercion::Count, by), t, n);
        }
        self.coerce(by, t, n)
    }

    /// The method for an operator on values of a type that is not known here, but is a number (TYP-54), or on vectors (TYP-25).
    pub(crate) fn of_number(&self, op: BinOp, t: Ty) -> Option<(TraitRef, DefId)> {
        let method = match op {
            BinOp::Add => "plus",
            BinOp::Sub => "minus",
            BinOp::Mul => "times",
            BinOp::Div => "divided",
            BinOp::Rem => "remainder",
            BinOp::And => "both",
            BinOp::Or => "either",
            BinOp::Xor => "differing",
            BinOp::Shl => "shifted_left",
            BinOp::Shr => "shifted_right",
            _ => return None,
        };
        let t = self.plain(t);
        let bitwise = matches!(op, BinOp::And | BinOp::Or | BinOp::Xor | BinOp::Shl | BinOp::Shr);
        let def = match &*self.kind(t) {
            TyKind::Param(..) | TyKind::Proj(..) if !bitwise => self.cx.lang("Number")?,
            TyKind::Adt(d, _) if Some(*d) == self.cx.lang("Simd") => self.cx.lang(if bitwise { "SimdBitwise" } else { "SimdArithmetic" })?,
            _ => return None,
        };
        let r = TraitRef { def, args: vec![Arg::Ty(t)] };
        self.cx.prove(&r, &self.env)?;
        let &m = self.cx.def(def).members.iter().find(|m| self.cx.def(**m).name == method)?;
        Some((r, m))
    }
    pub(crate) fn number(&mut self, (r, m): (TraitRef, DefId), a: Expr, b: Expr, n: &Node) -> Expr {
        let t = self.plain(a.ty);
        let (callee, effects) = self.implementation(r, m, Vec::new());
        self.effect(&effects, n, "this calculation");
        self.mk(ExprKind::Call(callee, vec![a, b], None), t, n)
    }

    /// An operation on two numbers that stand in the program, or are constants: the compiler calculates it, so it has no
    /// effects. One that would trap is an error (TYP-6, EFF-5). With a constant it is not, because whether it is ever reached
    /// can depend on the same constant.
    fn calculated(&mut self, op: BinOp, a: &Expr, b: &Expr, n: &Node) -> Option<Expr> {
        let t = self.plain(a.ty);
        let TyKind::Int(i) = *self.kind(t) else { return None };
        let (x, y) = (self.fixed_number(a)?, self.fixed_number(b)?);
        let named = !matches!((&*a.kind, &*b.kind), (ExprKind::Int(_), ExprKind::Int(_)));
        if self.plain(b.ty) != t {
            return None;
        }
        let (p, q) = (x as i128, y as i128);
        // A number with its sign, if 128 bits hold it: `Ok` for one that is not negative.
        let signed = |v: Option<i128>| v.map(|v| if v < 0 { Err(v) } else { Ok(v as u128) });
        let plain = |v: Option<u128>| v.map(Ok);
        let exact: Option<Result<u128, i128>> = match (op, i.signed()) {
            (BinOp::Add, true) => signed(p.checked_add(q)),
            (BinOp::Sub, true) => signed(p.checked_sub(q)),
            (BinOp::Mul, true) => signed(p.checked_mul(q)),
            (BinOp::Div, true) => signed(p.checked_div(q)),
            (BinOp::Rem, true) => signed(p.checked_rem(q)),
            (BinOp::Add, _) => plain(x.checked_add(y)),
            (BinOp::Sub, _) => plain(x.checked_sub(y)),
            (BinOp::Mul, _) => plain(x.checked_mul(y)),
            (BinOp::Div, _) => plain(x.checked_div(y)),
            (BinOp::Rem, _) => plain(x.checked_rem(y)),
            _ => {
                let v = match op {
                    BinOp::And => x & y,
                    BinOp::Or => x | y,
                    BinOp::Xor => x ^ y,
                    _ if y >= i.bits() as u128 => {
                        if named {
                            return None;
                        }
                        self.report("TYP-6", n, format!("`{i}` has {} bits, so this shifts too far", i.bits()), None);
                        return Some(self.mk(ExprKind::Error, t, n));
                    }
                    BinOp::Shl => i.wrap(x << y),
                    _ if i.signed() => (p >> y) as u128,
                    _ => x >> y,
                };
                return Some(self.mk(ExprKind::Int(v), t, n));
            }
        };
        let value = match exact {
            Some(Ok(v)) if v <= i.max() => v,
            Some(Err(v)) if v >= i.min() => v as u128,
            _ if named => return None,
            _ => {
                let what = match exact {
                    None if y == 0 => "this divides by 0".to_string(),
                    Some(Ok(v)) => format!("this is {v}, which `{i}` does not hold"),
                    Some(Err(v)) => format!("this is {v}, which `{i}` does not hold"),
                    None => format!("the result is outside of what `{i}` holds"),
                };
                let divided = y == 0 && exact.is_none();
                self.report("TYP-6", n, what, (!divided).then(|| format!("`{i}` holds {} to {}", i.min(), i.max())));
                return Some(self.mk(ExprKind::Error, t, n));
            }
        };
        Some(self.mk(ExprKind::Int(value), t, n))
    }

    /// An operand of a calculation. A borrow of a number is reported once and then read, so that the
    /// rest of the expression is checked as it was meant.
    fn unborrowed(&mut self, e: Expr, n: &Node, op: BinOp) -> Expr {
        let t = self.plain(e.ty);
        let (TyKind::Ref(x) | TyKind::RefMut(x)) = &*self.kind(t) else { return e };
        if !matches!(&*self.kind(self.plain(*x)), TyKind::Int(_) | TyKind::Float(_)) {
            return e;
        }
        let message = format!("`{}` calculates with numbers, and this is a borrow of one, `{}`", sign_of(op), self.show(t));
        self.not_a_borrow(n, message);
        self.mk(ExprKind::Deref(e), *x, n)
    }

    fn compare(&mut self, op: BinOp, a: Expr, b: Expr, n: &'a Node) -> Expr {
        let bool_ = self.cx.types.bool();
        let (l, r) = (n.node(f::BINARY_LHS).expect("a left side"), n.node(f::BINARY_RHS).expect("a right side"));
        // It does not matter that one says more about what is `static`.
        let common = |t: Ty| if a.never || b.never || self.plain(a.ty) == self.plain(b.ty) { self.plain(t) } else { self.cx.looser(t) };
        let t = common(if a.never { b.ty } else { a.ty });
        let other = common(b.ty);
        // Text is compared as text, and what a borrow refers to as its value.
        for (x, y, side) in [(t, other, l), (other, t, r)] {
            let behind = match &*self.kind(x) {
                TyKind::Ref(e) | TyKind::RefMut(e) if self.is_copy(*e) && !matches!(&*self.kind(y), TyKind::Ref(_) | TyKind::RefMut(_) | TyKind::Error | TyKind::Never) => Some(self.plain(*e)),
                TyKind::Adt(d, _) if self.cx.is_lang(*d, "String") && *self.kind(y) == TyKind::Str => Some(y),
                _ => None,
            };
            if let Some(to) = behind {
                self.mismatch(x, to, side);
                return self.mk(ExprKind::Error, bool_, n);
            }
        }
        // Two values are compared as the type that both can have.
        let t = if other != t && self.reaches(t, other) { other } else { t };
        let (a, b) = (self.coerce(a, t, l), self.coerce(b, t, r));
        let equality = matches!(op, BinOp::Eq | BinOp::Ne);
        match &*self.kind(t) {
            TyKind::Int(_) | TyKind::Float(_) | TyKind::Char | TyKind::Bool => return self.mk(ExprKind::Binary(op, a, b), bool_, n),
            TyKind::Ptr(_) | TyKind::PtrMut(_) if equality => return self.mk(ExprKind::Binary(op, a, b), bool_, n),
            TyKind::Error | TyKind::Never => return self.mk(ExprKind::Error, bool_, n),
            _ => {}
        }
        if self.is_error(&a) || self.is_error(&b) {
            return self.mk(ExprKind::Error, bool_, n);
        }
        let name = if equality { "PartialEq" } else { "PartialOrd" };
        let holds = |me: &Self| {
            let def = me.cx.lang(name)?;
            let r = TraitRef { def, args: vec![Arg::Ty(t)] };
            me.cx.prove(&r, &me.env).map(|_| r)
        };
        let Some(implements) = holds(self) else {
            if *self.kind(t) == TyKind::Bool {
                return self.undefined_operator(sign_of(op), t, n);
            }
            let fix = self.implementing(t, name);
            let hint = match &*self.kind(t) {
                TyKind::Adt(d, _) if fix.is_none() && self.cx.def(*d).module == self.module() => Some(format!("add `@derive({name})` to `{}`, or implement it", self.show(t))),
                TyKind::Param(_, p) if fix.is_none() => Some(format!("add the bound: `{p}: {name}`")),
                _ => None,
            };
            self.report_fixed("TYP-38", n, format!("`{}` needs `{name}`, which `{}` does not implement", sign_of(op), self.show(t)), hint, fix.into_iter().collect());
            return self.mk(ExprKind::Error, bool_, n);
        };
        let method = match op {
            BinOp::Eq | BinOp::Ne => "eq",
            BinOp::Lt => "lt",
            BinOp::Le => "le",
            BinOp::Gt => "gt",
            _ => "ge",
        };
        let Some(&m) = self.cx.def(implements.def).members.iter().find(|m| self.cx.def(**m).name == method) else { return self.error(n) };
        let (callee, effects) = self.implementation(implements, m, Vec::new());
        self.effect(&effects, n, &format!("this `{}`, which calls `{method}`,", sign_of(op)));
        let (a, b) = (self.look_at(a, l), self.look_at(b, r));
        let call = self.mk(ExprKind::Call(callee, vec![a, b], None), bool_, n);
        if op == BinOp::Ne { self.mk(ExprKind::Not(call), bool_, n) } else { call }
    }

    /// Whether a value of one type coerces to another, without reporting anything.
    fn reaches(&self, from: Ty, to: Ty) -> bool {
        matches!((&*self.kind(from), &*self.kind(to)), (TyKind::RefMut(a), TyKind::Ref(b)) if a == b)
    }

    // ---- choices ----

    fn cond(&mut self, n: &'a Node, want: Option<Ty>) -> Expr {
        let test = self.check(n.node(f::COND_TEST).expect("a condition"), self.cx.types.bool());
        let (l, r) = (n.node(f::COND_THEN).expect("a value"), n.node(f::COND_ELSE).expect("a value"));
        // Where text is written, the chosen value is what is written, so it has a type of its own.
        let want = want.filter(|t| !self.is_args(*t));
        let (a, b) = self.pair(l, r, want, false);
        let (of_a, of_b) = (a.ty, b.ty);
        let (a, b) = (self.as_args(a, of_b, l), self.as_args(b, of_a, r));
        // That a type is `static` may only come from the other value of an outer choice. Whoever needs it says so.
        let is_static = |s: &Self, e: &Expr| e.never || matches!(&*s.kind(e.ty), TyKind::Static(_));
        let want = want.filter(|t| !matches!(&*self.kind(*t), TyKind::Static(_)) || is_static(self, &a) && is_static(self, &b));
        let t = match want {
            Some(t) if !self.cx.types.has_error(t) => t,
            _ if a.never => b.ty,
            // Where one says more about what is `static`, it stands for the other.
            _ if says_more(self.cx, a.ty, b.ty) => b.ty,
            _ if says_more(self.cx, b.ty, a.ty) => a.ty,
            _ if self.cx.looser(a.ty) == self.cx.looser(b.ty) => self.cx.looser(a.ty),
            _ if self.reaches(a.ty, b.ty) => b.ty,
            _ => a.ty,
        };
        let (a, b) = (self.coerce(a, t, l), self.coerce(b, t, r));
        let never = test.never || a.never && b.never;
        Expr { never, ..self.mk(ExprKind::Cond(test, a, b), t, n) }
    }

    fn orelse(&mut self, n: &'a Node, want: Option<Ty>) -> Expr {
        let value = n.node(f::ORELSE_VALUE).expect("a value");
        let option = self.cx.lang("Option");
        let hint = want.zip(option).map(|(t, d)| self.cx.types.mk(TyKind::Adt(d, vec![Arg::Ty(t)])));
        let rhs = n.node(f::ORELSE_RHS).expect("a right side");
        let before = self.cx.problems.borrow().len();
        let e = self.expr(value, hint);
        if let Some(last) = last_operand(value) {
            // `a + map.get(k) orelse 0`: the last operand is the `Option`, and does not fit the others.
            let about = |p: &Problem| p.diagnostic.start == last.span.start as usize && p.diagnostic.end == last.span.end as usize && p.diagnostic.message.contains("this is `Option[");
            let found = self.cx.problems.borrow().iter().skip(before).position(about);
            if let Some(i) = found {
                self.cx.problems.borrow_mut().remove(before + i);
                self.takes_all("ERR-8", "orelse", n, value, last);
                self.ignored(rhs, want);
                return self.error(n);
            }
        }
        let t = match &*self.kind(self.plain(e.ty)) {
            TyKind::Adt(d, args) if Some(*d) == option => args[0].ty().expect("`Option` has a type argument"),
            TyKind::Error => {
                self.ignored(rhs, want);
                return self.error(n);
            }
            _ => {
                let hint = "`orelse` unwraps an `Option`; a call that can fail is handled with `catch`";
                self.report("ERR-8", value, format!("this is `{}`, not an `Option`", self.show(e.ty)), Some(hint.into()));
                self.ignored(rhs, want);
                return self.error(n);
            }
        };
        let handler = if rhs.kind == K::Block {
            Handler::Block(self.leaving(rhs, t, "ERR-8", "orelse value"))
        } else {
            Handler::Expr(self.check(rhs, t))
        };
        let never = e.never;
        Expr { never, ..self.mk(ExprKind::OrElse(e, handler), t, n) }
    }

    /// Looks for mistakes in the right side of an expression that is wrong already.
    fn ignored(&mut self, rhs: &'a Node, want: Option<Ty>) {
        if rhs.kind == K::Block {
            self.block(rhs);
        } else {
            self.expr(rhs, want);
        }
    }

    /// A block instead of a value of type `ty`, so it has to leave. Only `()` is there anyway.
    fn leaving(&mut self, block: &'a Node, ty: Ty, code: &'static str, value: &str) -> crate::hir::Block {
        let b = self.block(block);
        if completes(&b) && ty != self.cx.types.unit() && !self.cx.types.has_error(ty) {
            let hint = format!("end it with `fail`, `return`, `break`, `continue` or `trap`; to go on with a value, write `{value}`");
            self.report(code, block, "this handler can end without leaving, and then the expression has no value", Some(hint));
        }
        b
    }

    /// Reports that `a + f() catch ..` would be about the sum, and offers parentheses around the last operand.
    fn takes_all(&mut self, code: &'static str, word: &str, whole: &Node, value: &Node, last: &Node) {
        let (start, end) = (last.span.start as usize, whole.span.end as usize);
        let at = |at: usize, text: &str| Replacement { start: at, end: at, text: text.into() };
        let fix = Fix { title: "put parentheses around the last part".into(), grade: Grade::Review, replace: vec![at(start, "("), at(end, ")")] };
        let hint = format!("write `.. ({} {word} ..)`, or give the call a line of its own", short(last));
        self.report_fixed(code, value, format!("`{word}` is about all of `{}`, and not only about its last part", short(value)), Some(hint), vec![fix]);
    }

    fn catch(&mut self, n: &'a Node, want: Option<Ty>) -> Expr {
        let value = n.node(f::CATCH_VALUE).expect("a value");
        // The call may stand behind `await`.
        let waits = |mut n: &'a Node| {
            while n.kind == K::Unary && n.word(f::UNARY_OP) == Some("await") {
                n = n.node(f::UNARY_OPERAND).expect("an operand");
            }
            n
        };
        let last = last_operand(value).filter(|x| waits(x).kind == K::Call);
        let call = waits(last.unwrap_or(value));
        self.frame().handling.push(Handling::Catch(call, None));
        let e = self.expr(value, want);
        let Some(Handling::Catch(_, error)) = self.frame().handling.pop() else { unreachable!("pushed above") };
        let bad = self.is_error(&e);
        if let (Some(last), Some(_)) = (last, error) {
            self.takes_all("ERR-6", "catch", n, value, last);
        } else if error.is_none() && !bad {
            let hint = match &*self.kind(self.plain(e.ty)) {
                TyKind::Adt(d, _) if self.cx.is_lang(*d, "Option") => "an `Option` is unwrapped with `orelse`",
                TyKind::Adt(d, _) if self.cx.is_lang(*d, "Result") => "`.get()` turns a `Result` into a call that can fail",
                _ => "`catch` handles one call to a function that has a `fails` clause",
            };
            let is_result = matches!(&*self.kind(self.plain(e.ty)), TyKind::Adt(d, _) if self.cx.is_lang(*d, "Result"));
            let end = value.span.end as usize;
            let fix = is_result.then(|| Fix { title: "write `.get()`".into(), grade: Grade::Auto, replace: vec![Replacement { start: end, end, text: ".get()".into() }] });
            self.report_fixed("ERR-6", value, "this cannot fail, so there is nothing to catch".into(), Some(hint.into()), fix.into_iter().collect());
            if is_result {
                return self.error(n);
            }
        }
        let ty = e.ty;
        let error = error.unwrap_or(self.cx.types.error());
        let handler = n.node(f::CATCH_HANDLER).expect("a handler");
        let binder = n.text(f::CATCH_BINDER).unwrap_or("_");
        self.frame().scopes.push(Vec::new());
        let local = (binder != "_").then(|| self.declare(binder, error, false, n.span));
        let handler = if handler.kind == K::Block {
            Handler::Block(self.leaving(handler, ty, "ERR-6", "catch e => value"))
        } else {
            Handler::Expr(self.check(handler, ty))
        };
        self.frame().scopes.pop();
        if bad {
            return self.error(n);
        }
        self.mk(ExprKind::Catch(e, local, handler), ty, n)
    }

    // ---- arrays, closures and f-strings ----

    fn array(&mut self, n: &'a Node, want: Option<Ty>) -> Expr {
        let nodes = n.list(f::ARRAY_ELEMS);
        let mut elem = want.and_then(|t| if let TyKind::Array(e, _) = &*self.kind(self.plain(t)) { Some(*e) } else { None });
        let known = elem.filter(|t| !self.cx.types.has_error(*t));
        // An element with a type of its own gives it to the others.
        let first = nodes.iter().position(|e| known.is_none() && !self.soft(e)).unwrap_or(0);
        let mut out: Vec<Option<Expr>> = nodes.iter().map(|_| None).collect();
        for i in std::iter::once(first).chain((0..nodes.len()).filter(|i| *i != first)).take(nodes.len()) {
            let e = self.expr(&nodes[i], elem);
            let e = match known.or(elem.filter(|_| i != first)) {
                Some(t) => self.coerce(e, t, &nodes[i]),
                // Literals are `static`, and what is asked for is hardly ever.
                None => self.coerce_plain(e, &nodes[i]),
            };
            if known.is_none() && i == first {
                elem = Some(e.ty);
            }
            out[i] = Some(e);
        }
        let Some(t) = known.or(elem).filter(|_| !nodes.is_empty() || known.is_some()) else {
            self.report("TYP-46", n, "nothing says what type the elements of this array have", None);
            return self.error(n);
        };
        let ty = self.cx.types.mk(TyKind::Array(t, Const::Value(nodes.len() as u64)));
        self.mk(ExprKind::Array(out.into_iter().flatten().collect()), ty, n)
    }

    fn coerce_plain(&mut self, e: Expr, at: &Node) -> Expr {
        let t = self.plain(e.ty);
        self.coerce(e, t, at)
    }

    fn repeat(&mut self, n: &'a Node, want: Option<Ty>) -> Expr {
        let value = n.node(f::ARRAY_REPEAT_VALUE).expect("a value");
        let len = n.node(f::ARRAY_REPEAT_LEN).expect("a length");
        let elem = want.and_then(|t| if let TyKind::Array(e, _) = &*self.kind(self.plain(t)) { Some(*e) } else { None });
        let e = self.expr(value, elem);
        let e = match elem.filter(|t| !self.cx.types.has_error(*t)) {
            Some(t) => self.coerce(e, t, value),
            None => self.coerce_plain(e, value),
        };
        let count = self.cx.const_expr(len, &self.sc);
        let constant = matches!(&*e.kind, ExprKind::Const(..));
        if !constant && !self.is_error(&e) && !self.is_copy(e.ty) && count != Const::Value(1) && count != Const::Value(0) {
            let message = format!("`[x; N]` repeats a value by copying it, and `{}` is not `Copy`", self.show(e.ty));
            self.report("TYP-14", n, message, Some("a constant can also be repeated".into()));
        }
        let ty = self.cx.types.mk(TyKind::Array(e.ty, count.clone()));
        self.mk(ExprKind::Repeat(e, count), ty, n)
    }

    fn fstring(&mut self, n: &'a Node) -> Expr {
        let mut pieces = Vec::new();
        let mut effects = Effects::default();
        for p in n.list(f::FSTRING_PARTS) {
            if p.kind == K::FstrText {
                let text = p.text(f::FSTR_TEXT_VALUE).unwrap_or("").replace("{{", "{").replace("}}", "}");
                pieces.push(Piece::Text(unescape_text(&text).unwrap_or(text)));
                continue;
            }
            let Some(node) = p.node(f::FSTR_INTERP_EXPR) else { continue };
            let outer = self.interpolated.replace(node);
            let e = self.expr(node, None);
            self.interpolated = outer;
            if self.is_error(&e) {
                continue;
            }
            let ty = self.plain(e.ty);
            let e = Expr { ty, ..e };
            let form = p.text(f::FSTR_INTERP_SPEC).unwrap_or("");
            if Spec::parse(form).is_none() {
                let hint = if form.contains('?') {
                    "write `{x}`: what implements `Format` has one form, for people and for tests"
                } else {
                    "in this order, all of them optional: `<`, `>` or `^` with a character before it, `+`, `0`, the width, `.` with the digits behind the point, and `x`, `X`, `o` or `b`"
                };
                self.report("TYP-24", node, format!("`{}` is no form for a value", form.trim_start_matches(':')), Some(hint.into()));
            }
            let format = self.cx.lang("Format").map(|def| TraitRef { def, args: vec![Arg::Ty(ty)] });
            let Some(r) = format.filter(|r| self.cx.prove(r, &self.env).is_some()) else {
                let fix = self.implementing(ty, "Format");
                let hint = match &*self.kind(ty) {
                    _ if fix.is_some() => None,
                    TyKind::Adt(d, _) if self.cx.is_lang(*d, "Option") => Some("unwrap it first, with `orelse`".to_string()),
                    TyKind::Adt(d, _) if self.cx.def(*d).module == self.module() => Some(format!("add `@derive(Format)` to `{}`, or implement it", self.show(ty))),
                    TyKind::Param(_, p) => Some(format!("add the bound: `{p}: Format`")),
                    _ => None,
                };
                self.report_fixed("TYP-24", node, format!("a `{}` cannot be interpolated, because it does not implement `Format`", self.show(ty)), hint, fix.into_iter().collect());
                continue;
            };
            if let Some(&m) = self.cx.def(r.def).members.first() {
                effects.add(&self.implementation(r.clone(), m, Vec::new()).1);
            }
            let spec = p.text(f::FSTR_INTERP_SPEC).unwrap_or("").trim_start_matches(':').to_string();
            pieces.push(Piece::Value(self.look_at(e, node), r, spec));
        }
        // Writing it has the effects of its operands, and `Formatter` itself only traps.
        let ty = self.cx.lang("Args").map_or(self.cx.types.error(), |d| self.cx.types.mk(TyKind::Adt(d, vec![Arg::Effects(effects)])));
        self.mk(ExprKind::Format(pieces), ty, n)
    }

    fn closure(&mut self, n: &'a Node) -> Expr {
        let given = self.given.take();
        let mut captures: Vec<(&'a str, Expr, bool)> = Vec::new();
        for c in n.list(f::CLOSURE_CAPTURES) {
            let name = c.text(f::CAPTURE_NAME).unwrap_or("");
            let Some(l) = self.lookup(name) else {
                if self.outside(name) {
                    self.report("SYN-37", c, format!("`{name}` belongs to a function further out; capture it there first"), None);
                }
                continue;
            };
            let local = self.here().locals[l as usize].clone();
            let e = self.mk(ExprKind::Local(l), local.ty, c);
            // Of a variable that is a borrow, what it leads to is lent, so that no closure holds a borrow of one.
            let e = match *self.kind(self.plain(local.ty)) {
                TyKind::Ref(inner) | TyKind::RefMut(inner) if c.word(f::CAPTURE_MODE) != Some("move") => self.mk(ExprKind::Deref(e), inner, c),
                _ => e,
            };
            let e = match c.word(f::CAPTURE_MODE) {
                Some("ref") => self.borrow(false, e, c),
                Some("ref_mut") => self.borrow(true, e, c),
                _ => e,
            };
            // A captured borrow does not change; a captured variable changes if it could before.
            let mutable = local.mutable && c.word(f::CAPTURE_MODE) == Some("move");
            captures.push((name, e, mutable));
        }
        let ret = n.node(f::CLOSURE_RET).map_or(self.cx.types.unit(), |t| self.lower(t));
        let fails = n.node(f::CLOSURE_FAILS).map(|t| self.lower(t));
        let declared = n.node(f::CLOSURE_EFFECTS).map(|e| self.cx.effects(Some(e), &self.sc));
        let depth = self.here().unsafe_depth;
        let before = self.cx.problems.borrow().len();
        self.frames.push(Frame::new(ret, fails, declared.clone()));
        self.frame().unsafe_depth = depth;
        for (name, e, mutable) in &captures {
            self.declare(name, e.ty, *mutable, e.span);
        }
        let mut params = Vec::new();
        for (i, p) in n.params(f::CLOSURE_PARAMS).enumerate() {
            let ty = p.node(f::PARAM_TYPE).map_or(self.cx.types.error(), |t| self.lower(t));
            // A parameter need not say that what it gets is `static` (SYN-37).
            let ty = given.as_ref().and_then(|g| g.get(i)).copied().filter(|g| says_more(self.cx, *g, ty)).unwrap_or(ty);
            self.declare(p.text(f::PARAM_NAME).unwrap_or(""), ty, false, p.span);
            params.push(ty);
        }
        let body = n.node(f::CLOSURE_BODY).expect("a closure has a body");
        let block = self.block(body);
        self.must_return(&block, body, ret);
        let fr = self.frames.pop().expect("pushed above");
        if let (Some(clause), Some(mut all), false) = (n.node(f::CLOSURE_EFFECTS), declared.clone(), fr.reported.is_empty()) {
            all.add(&fr.used);
            let fix = self.closure_effects(clause, &all);
            for p in self.cx.problems.borrow_mut()[before..].iter_mut().filter(|p| p.diagnostic.code == "EFF-6" && p.diagnostic.fixes.is_empty()) {
                p.diagnostic.message = p.diagnostic.message.replace("this function does not", "this closure does not");
                p.diagnostic.hint = Some(format!("declare `effects {all}`, or leave the clause out: a closure without one has the effects of its body"));
                p.diagnostic.fixes = vec![fix.clone()];
            }
        }
        let count = captures.len();
        let names: Vec<String> = fr.locals[count..count + params.len()].iter().map(|l| l.name.clone()).collect();
        let body = Body {
            locals: fr.locals,
            params: count + params.len(),
            captures: count,
            ret,
            fails,
            used: fr.used.clone(),
            requires: Vec::new(),
            ensures: Vec::new(),
            old: Vec::new(),
            result: None,
            block,
        };
        let kind = crate::usage::kind(&body, &|t| self.is_copy(t));
        let effects = declared.unwrap_or(fr.used);
        let mut clauses = crate::cx::Clauses::read(n.list(f::CLOSURE_PARAMS), n.node(f::CLOSURE_RET_DEPS), &names);
        // Without a clause, the result may borrow from every parameter that borrows (MEM-20).
        if clauses.ret.is_none() && self.cx.is_ref(ret, &self.sc.generics) {
            clauses.ret = Some((0..).zip(&params).filter(|(_, t)| self.cx.is_ref(**t, &self.sc.generics)).map(|(i, _)| (i, false)).collect());
        }
        let closure = Closure {
            owner: self.owner,
            module: self.module(),
            ty: FnTy { params, fails, effects, ret, c: false },
            captures: captures.iter().map(|c| c.1.ty).collect(),
            kind,
            clauses,
            body: Some(body.into()),
        };
        let id = self.cx.closures.borrow().len() as u32;
        self.cx.closures.borrow_mut().push(closure);
        let args = self.sc.generics.identity(&self.cx.types);
        let ty = self.cx.types.mk(TyKind::Closure(id, args.clone()));
        self.mk(ExprKind::Closure(id, args, captures.into_iter().map(|c| c.1).collect()), ty, n)
    }
}

pub fn sign_of(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Rem => "%",
        BinOp::And => "&",
        BinOp::Or => "|",
        BinOp::Xor => "^",
        BinOp::Shl => "<<",
        BinOp::Shr => ">>",
        BinOp::Eq => "==",
        BinOp::Ne => "!=",
        BinOp::Lt => "<",
        BinOp::Le => "<=",
        BinOp::Gt => ">",
        BinOp::Ge => ">=",
    }
}

/// The text of a literal between its quotes, with its escapes replaced (LEX-14).
pub fn unescape(lexeme: &str, quote: char) -> Option<String> {
    unescape_text(lexeme.strip_prefix(quote)?.strip_suffix(quote)?)
}

pub fn unescape_text(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        out.push(match chars.next()? {
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            '0' => '\0',
            'x' => {
                let mut hex = String::new();
                for _ in 0..2 {
                    hex.extend(chars.next());
                }
                u8::from_str_radix(&hex, 16).ok()? as char
            }
            'u' => {
                let mut hex = String::new();
                chars.next();
                while let Some(c) = chars.next().filter(|c| *c != '}') {
                    hex.push(c);
                }
                char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?
            }
            other => other,
        });
    }
    Some(out)
}

pub fn unescape_bytes(lexeme: &str) -> Vec<u8> {
    let text = lexeme.strip_prefix("b\"").and_then(|s| s.strip_suffix('"')).unwrap_or("");
    // In a byte string `\xNN` may be any byte, and each becomes the character with that number.
    unescape_text(text).unwrap_or_default().chars().map(|c| c as u32 as u8).collect()
}

/// The last operand of a calculation or a comparison.
fn last_operand(n: &Node) -> Option<&Node> {
    let joins = matches!(n.word(f::BINARY_OP), Some("and" | "or" | "range" | "range_incl"));
    if n.kind == K::Binary && !joins { n.node(f::BINARY_RHS) } else { None }
}

/// The parts of `a + b + c`, from left to right.
fn leaves(n: &Node) -> Vec<&Node> {
    let mut out = Vec::new();
    let mut left = n;
    while left.kind == K::Binary && left.word(f::BINARY_OP) == Some("add") {
        out.extend(left.node(f::BINARY_RHS));
        let Some(l) = left.node(f::BINARY_LHS) else { break };
        left = l;
    }
    out.push(left);
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_are_replaced() {
        assert_eq!(unescape(r#""a\n\x41\u{e9}\\""#, '"').unwrap(), "a\nA\u{e9}\\");
        assert_eq!(unescape_bytes(r#"b"\xff\0z""#), [255, 0, b'z']);
        assert_eq!(unescape(r"'\''", '\'').unwrap(), "'");
    }
}
