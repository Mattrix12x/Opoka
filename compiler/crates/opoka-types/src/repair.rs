//! What to write where a type does not fit. The types on both sides often leave one choice, and then the
//! diagnostic carries it as a fix that a tool may apply (PRO-10).

use crate::builtin;
use crate::hir::Expr;
use crate::check::{short, Counter, Fcx};
use crate::cx::Pred;
use crate::cx::Cx;
use crate::cx::{DefKind, GParam};
use crate::expr::unescape_text;
use crate::ty::{Arg, DefId, Effects, Int, TraitRef, Ty, TyKind};
use opoka_diag::{Fix, Grade, Replacement};
use opoka_syntax::tree::byte_literal;
use opoka_tree::{field as f, Kind as K, Node, Span};

/// Whether a variable is only used in indexes of a loop's body, where every index has to be a `usize`, and
/// where it is printed.
fn only_indexes(n: &Node, name: &str, inside: bool) -> bool {
    match n.kind {
        K::Name => inside || n.text(f::NAME_NAME) != Some(name),
        K::Index => n.node(f::INDEX_BASE).is_none_or(|b| only_indexes(b, name, false)) && n.list(f::INDEX_ARGS).iter().all(|a| only_indexes(a, name, true)),
        K::Arg | K::Binary | K::Unary => n.children().all(|c| only_indexes(c, name, inside)),
        K::FstrInterp => n.children().all(|c| only_indexes(c, name, true)),
        _ => n.children().all(|c| only_indexes(c, name, false)),
    }
}

/// What an expression becomes: text around it, or around what it borrows.
struct Change<'n> {
    at: &'n Node,
    before: String,
    after: String,
    grade: Grade,
}

/// Whether `.x` and prefix operators apply to the whole of an expression as it is written.
fn is_tight(n: &Node) -> bool {
    !matches!(n.kind, K::Unary | K::Binary | K::Cond | K::Orelse | K::Catch | K::Closure)
}

/// What a borrow expression, `&x` or `&mut x`, is a borrow of.
fn lent(n: &Node) -> Option<&Node> {
    if n.kind == K::Unary && matches!(n.word(f::UNARY_OP), Some("ref" | "ref_mut")) { n.node(f::UNARY_OPERAND) } else { None }
}

fn around<'n>(at: &'n Node, before: impl Into<String>, after: impl Into<String>) -> Change<'n> {
    Change { at, before: before.into(), after: after.into(), grade: Grade::Auto }
}

impl<'c, 'a> Fcx<'c, 'a> {
    pub fn report_fixed(&self, code: &'static str, at: &Node, message: String, hint: Option<String>, fixes: Vec<Fix>) {
        let before = self.cx.problems.borrow().len();
        self.report(code, at, message, hint);
        if let Some(p) = self.cx.problems.borrow_mut().get_mut(before) {
            p.diagnostic.fixes = fixes;
        }
    }

    /// The fix that imports something, if somebody has written this code.
    pub fn importing(&self, path: &str) -> Vec<Fix> {
        let s = &self.cx.modules[self.module()];
        if self.cx.def(self.owner).derived { Vec::new() } else { vec![opoka_syntax::undefined::import(s.text, s.tree, path, Grade::Auto)] }
    }

    /// The fix for a change of the expression `whole`, if someone wrote it: derived code has no text.
    fn fix(&self, whole: &Node, c: Change) -> Option<Fix> {
        if self.cx.def(self.owner).derived {
            return None;
        }
        let binds = c.before.ends_with(['*', '&', ' ']) || c.before.is_empty() && c.after.starts_with('.');
        let (open, close) = if binds && !is_tight(c.at) { ("(", ")") } else { ("", "") };
        let (start, from, to) = (whole.span.start as usize, c.at.span.start as usize, c.at.span.end as usize);
        let replace = vec![
            Replacement { start, end: from, text: format!("{}{open}", c.before) },
            Replacement { start: to, end: whole.span.end as usize, text: format!("{close}{}", c.after) },
        ];
        let title = format!("write `{}{open}{}{close}{}`", c.before, short(c.at), c.after);
        Some(Fix { title, grade: c.grade, replace: replace.into_iter().filter(|r| r.start != r.end || !r.text.is_empty()).collect() })
    }

    /// What makes a type implement a trait that `@derive` can write: the attribute on a type of this module, and on
    /// the others that it needs, or a bound for a type parameter. Neither changes what a program does.
    pub fn implementing(&self, t: Ty, name: &str) -> Option<Fix> {
        if !matches!(name, "Clone" | "PartialEq" | "Eq" | "PartialOrd" | "Ord" | "Hash" | "Format") || self.cx.def(self.owner).derived {
            return None;
        }
        // What each asks for itself.
        let with: &[&str] = match name {
            "Eq" => &["PartialEq", "Eq"],
            "PartialOrd" => &["PartialEq", "PartialOrd"],
            "Ord" => &["PartialEq", "Eq", "PartialOrd", "Ord"],
            "Clone" => &["Clone"],
            "PartialEq" => &["PartialEq"],
            "Hash" => &["Hash"],
            _ => &["Format"],
        };
        let mut t = self.plain(t);
        while let TyKind::Ref(x) | TyKind::RefMut(x) = *self.kind(t) {
            t = self.plain(x);
        }
        if let TyKind::Param(i, p) = &*self.kind(t) {
            let node = self.sc.generics.params.get(*i as usize)?.node.filter(|n| n.kind == K::GenericType && n.node(f::GENERIC_TYPE_DEFAULT).is_none())?;
            let bounds = node.list(f::GENERIC_TYPE_BOUNDS);
            let at = bounds.last().unwrap_or(node).span.end as usize;
            let text = if bounds.is_empty() { format!(": {name}") } else { format!(" + {name}") };
            return Some(Fix { title: format!("add the bound: `{p}: {name}`"), grade: Grade::Auto, replace: vec![Replacement { start: at, end: at, text }] });
        }
        let mut items: Vec<(DefId, DefId)> = Vec::new();
        if !with.iter().all(|x| self.derivable(t, self.cx.lang(x), &mut Vec::new(), &mut items)) || items.is_empty() {
            return None;
        }
        items.sort_by_key(|(d, _)| self.cx.def(*d).node.span.start);
        items.dedup();
        let mut replace: Vec<Replacement> = Vec::new();
        let mut last = None;
        for (d, tr) in items {
            let node = self.cx.def(d).node;
            let attrs = node.list(if node.kind == K::Struct { f::STRUCT_ATTRS } else { f::ENUM_ATTRS });
            let word = self.cx.def(tr).name;
            // It is there, and something else is wrong with it.
            let derived = |a: &Node| a.list(f::ATTR_ARGS).iter().any(|w| w.text(f::ATTR_WORD_NAME) == Some(word));
            if attrs.iter().any(|a| a.text(f::ATTR_NAME) == Some("derive") && derived(a)) {
                return None;
            }
            let written = attrs.iter().find(|a| a.text(f::ATTR_NAME) == Some("derive")).and_then(|a| a.list(f::ATTR_ARGS).last());
            let (at, text) = match written {
                Some(a) => (a.span.end as usize, format!(", {word}")),
                None => (node.span.start as usize, format!("@derive({word})\n")),
            };
            match replace.last_mut().filter(|_| last == Some(d)) {
                Some(r) if written.is_some() => r.text.push_str(&text),
                Some(r) => r.text = format!("{}, {word})\n", r.text.trim_end_matches(")\n")),
                None => replace.push(Replacement { start: at, end: at, text }),
            }
            last = Some(d);
        }
        let shown = with.iter().filter(|x| self.cx.lang(x).is_some_and(|def| self.cx.prove(&TraitRef { def, args: vec![Arg::Ty(t)] }, &self.env).is_none()));
        let shown: Vec<&str> = shown.copied().collect();
        Some(Fix { title: format!("add `@derive({})` to `{}`", shown.join(", "), self.show(t)), grade: Grade::Auto, replace })
    }

    /// Whether a type has a trait, or would have it with `@derive` on the types in `items`.
    fn derivable(&self, t: Ty, def: Option<DefId>, seen: &mut Vec<Ty>, items: &mut Vec<(DefId, DefId)>) -> bool {
        let Some(def) = def else { return false };
        let t = self.plain(t);
        let has = |t: Ty| self.cx.prove(&TraitRef { def, args: vec![Arg::Ty(t)] }, &self.env).is_some();
        if seen.contains(&t) || has(t) {
            return true;
        }
        seen.push(t);
        match &*self.kind(t) {
            TyKind::Tuple(e) => e.iter().all(|x| self.derivable(*x, Some(def), seen, items)),
            TyKind::Array(e, _) => self.derivable(*e, Some(def), seen, items),
            TyKind::Adt(d, args) => {
                let own = self.cx.def(*d);
                if own.module == self.module() && matches!(own.kind, DefKind::Struct | DefKind::Enum) {
                    items.push((*d, def));
                    let count = self.cx.variants(*d).len() as u32;
                    return (0..count).all(|v| self.cx.fields(*d, v, args).iter().all(|x| self.derivable(x.ty, Some(def), seen, items)));
                }
                // A type of the library, such as `Vec[T]`, has the trait if what it holds has it.
                let mut easy = args.clone();
                for a in &mut easy {
                    if a.ty().is_some_and(|x| !has(x) && self.derivable(x, Some(def), seen, items)) {
                        *a = Arg::Ty(self.cx.types.bool());
                    }
                }
                has(self.cx.types.mk(TyKind::Adt(*d, easy)))
            }
            _ => false,
        }
    }

    /// A number as a larger type that has every value of its own.
    pub fn larger(&self, at: &Node, to: &str) -> Option<Fix> {
        self.fix(at, around(at, format!("{to}.from("), ")"))
    }

    /// Declares a variable with `var`, if `let` and its name declared it at `span`.
    pub(crate) fn as_variable(&self, name: &str, span: Span) -> Option<Fix> {
        let text = self.cx.modules[self.module()].text.get(..span.start as usize)?;
        let start = text.trim_end().strip_suffix("let")?.len();
        Some(Fix { title: format!("declare `{name}` with `var`"), grade: Grade::Auto, replace: vec![Replacement { start, end: start + 3, text: "var".into() }] })
    }

    /// What this function may do at most, because it implements a method of a trait that cannot be changed here.
    pub(crate) fn most(&self) -> Option<(String, Effects)> {
        let def = self.cx.def(self.owner);
        let parent = def.parent?;
        let m = method_of_trait(self.cx, parent, def.name)?;
        let of = self.cx.def(self.cx.def(m).parent?);
        let effects = self.cx.sig(m).ty.effects.clone();
        if of.module == def.module || !effects.params.is_empty() || !effects.of.is_empty() {
            return None;
        }
        Some((format!("{}.{}", of.name, def.name), effects))
    }

    /// Declares other effects for the function that is checked. What a function may do is a decision, so
    /// this is never certain.
    pub(crate) fn with_effects(&self, all: &Effects) -> Option<Fix> {
        let def = self.cx.def(self.owner);
        let n = def.node;
        if n.kind != K::Fn || def.derived {
            return None;
        }
        let mut replace = vec![clause_edit(self.cx.modules[def.module].text, n, all)?];
        // Without a clause, nobody has promised less, and a private function has no callers elsewhere that rely on it.
        let of_trait = def.parent.is_some_and(|p| self.cx.def(p).kind != DefKind::Impl || self.cx.header(p).trait_ref.is_some());
        // Nothing calls a test.
        let alone = ["test", "bench"].iter().any(|r| self.cx.attribute(self.owner, r).is_some());
        // A method of an own trait that says nothing of effects either: both have to say it.
        let both = def.parent.filter(|_| n.node(f::FN_EFFECTS).is_none()).and_then(|p| in_the_trait(self.cx, p, def.name, all));
        let shared = both.is_some();
        // The trait's method may do all of this already.
        let allowed = def.parent.and_then(|p| method_of_trait(self.cx, p, def.name)).filter(|_| n.node(f::FN_EFFECTS).is_none());
        let certain = shared || allowed.is_some_and(|m| all.beyond(&self.cx.sig(m).ty.effects).is_empty());
        replace.extend(both);
        replace.sort_by_key(|r| r.start);
        let grade = if alone || certain || n.node(f::FN_EFFECTS).is_none() && !of_trait && self.cx.visibility(self.owner).is_none() { Grade::Auto } else { Grade::Review };
        Some(Fix { title: format!("declare `effects {all}`{}", if shared { " here and in the trait" } else { "" }), grade, replace })
    }

    /// Lets what a function is called with have these effects too. Without a clause nobody has promised less, if the function is private
    /// or may have them itself.
    pub(crate) fn allowing(&self, p: &Pred, over: &Effects, of: DefId) -> Option<Fix> {
        let Pred::Call(t, kind, sig) = p else { return None };
        let TyKind::Param(i, _) = &*self.kind(*t) else { return None };
        let def = self.cx.def(of);
        if def.kind != DefKind::Fn || def.module != self.module() || def.derived || !over.params.is_empty() || !over.of.is_empty() {
            return None;
        }
        let node = self.cx.generics(of).params.get(*i as usize)?.node.filter(|n| n.kind == K::GenericType)?;
        let bound = node.list(f::GENERIC_TYPE_BOUNDS).iter().find_map(|b| b.node(f::BOUND_SIG))?;
        let mut all = sig.effects.clone();
        all.add(over);
        let text = self.cx.modules[def.module].text;
        let replace = match bound.node(f::BOUND_SIG_EFFECTS) {
            Some(_) if !sig.effects.params.is_empty() || !sig.effects.of.is_empty() => return None,
            Some(e) => Replacement { start: e.span.start as usize, end: e.span.end as usize, text: format!("effects {all}") },
            None => {
                let from = match bound.node(f::BOUND_SIG_FAILS) {
                    Some(e) => e.span.end as usize,
                    None => {
                        let last = bound.list(f::BOUND_SIG_PARAMS).last().map_or(bound.span.start, |p| p.span.end) as usize;
                        last + text.get(last..)?.find(')')? + 1
                    }
                };
                // A clause that says what is so without one is not in the tree.
                if text.get(from..)?.trim_start().starts_with("effects") {
                    return None;
                }
                Replacement { start: from, end: from, text: format!(" effects {all}") }
            }
        };
        let free = bound.node(f::BOUND_SIG_EFFECTS).is_none() && (self.cx.visibility(of).is_none() || over.beyond(&self.cx.sig(of).ty.effects).is_empty());
        let title = format!("let `{}` take a `{kind}` with `effects {all}`", def.name);
        Some(Fix { title, grade: if free { Grade::Auto } else { Grade::Review }, replace: vec![replace] })
    }

    /// Declares other effects for a closure. Only the function that it stands in relies on them.
    pub(crate) fn closure_effects(&self, clause: &Node, all: &Effects) -> Fix {
        let replace = Replacement { start: clause.span.start as usize, end: clause.span.end as usize, text: format!("effects {all}") };
        Fix { title: format!("declare `effects {all}`"), grade: Grade::Auto, replace: vec![replace] }
    }

    /// Reports that an expression of one type stands where another is expected (TYP-3, TYP-45).
    pub fn mismatch(&self, from: Ty, to: Ty, at: &Node) {
        let (shown, want) = (self.show(from), self.show(to));
        let kept = matches!(&*self.kind(from), TyKind::Closure(..)) && self.plain(to) == from;
        let message = if kept {
            "a callable that borrows nothing is expected here, and this closure borrows".into()
        } else {
            format!("`{want}` is expected here, and this is `{shown}`")
        };
        let number = |k: &TyKind| matches!(k, TyKind::Int(_) | TyKind::Float(_) | TyKind::Char | TyKind::Bool);
        let code = if number(&self.kind(self.plain(from))) && number(&self.kind(self.plain(to))) { "TYP-45" } else { "TYP-3" };
        let changes = self.changes(from, to, at);
        // The cause may be another one than the type of this expression.
        let better = self.counted(to, at).or_else(|| self.divided(from, to, at)).or_else(|| Some((self.other_literal(to, at)?, String::new()))).or_else(|| self.kept(from, to)).or_else(|| Some((self.cloned(from, to, at)?, String::new())));
        // A certain fix says what a hint would.
        let certain = changes.iter().any(|c| c.grade == Grade::Auto) || better.as_ref().is_some_and(|b| b.0.grade == Grade::Auto);
        let hint = if certain { None } else { better.as_ref().map(|b| b.1.clone()).or_else(|| self.advice(from, to, at)) };
        let fixes = better.map(|b| b.0).into_iter().chain(changes.into_iter().filter_map(|c| self.fix(at, c))).collect();
        self.report_fixed(code, at, message, hint, fixes);
    }

    /// `x.clone()` of a borrow whose type cannot be cloned copies the borrow. What was meant is the value.
    fn cloned(&self, from: Ty, to: Ty, at: &Node) -> Option<Fix> {
        let callee = at.node(f::CALL_CALLEE).filter(|c| at.kind == K::Call && c.kind == K::Dot && c.text(f::DOT_MEMBER) == Some("clone"))?;
        let lent = matches!(*self.kind(self.plain(from)), TyKind::Ref(x) if self.plain(x) == self.plain(to));
        callee.node(f::DOT_BASE).filter(|_| lent)?;
        self.implementing(to, "Clone")
    }

    /// The loop over plain numbers whose variable stands in `at`.
    fn counter(&self, at: &Node) -> Option<&Counter<'a>> {
        match at.kind {
            K::Name => {
                let id = self.lookup(at.text(f::NAME_NAME)?)?;
                self.here().counters.iter().find(|c| c.variable == id)
            }
            K::Binary | K::Unary => at.children().find_map(|x| self.counter(x)),
            _ => None,
        }
    }

    /// `for i in 0..3` counts with `i64`. Where `i` has to be another integer, the range should say so.
    fn counted(&self, to: Ty, at: &Node) -> Option<(Fix, String)> {
        if !matches!(&*self.kind(self.plain(to)), TyKind::Int(_)) || self.cx.def(self.owner).derived {
            return None;
        }
        let Counter { name, first, over: n, .. } = self.counter(at)?;
        let source = n.node(f::FOR_ITER)?;
        let (want, number) = (self.show(to), first.text(f::LIT_INT_VALUE)?);
        let grade = if want == "usize" && only_indexes(n.node(f::FOR_BODY)?, name, false) { Grade::Auto } else { Grade::Review };
        let end = first.span.end as usize;
        let counts = source.kind != K::Array;
        let title = if counts { format!("count with `{want}`: write `{number}_{want}`") } else { format!("write `{number}_{want}`") };
        let fix = Fix { title, grade, replace: vec![Replacement { start: end, end, text: format!("_{want}") }] };
        let what = if counts { "counts with" } else { "is an" };
        Some((fix, format!("`{name}` {what} `i64`, because nothing in `{}` says another type; `{number}_{want}` does", short(source))))
    }

    /// A quotient of whole numbers where a float is needed: most people want the exact one.
    fn divided(&self, from: Ty, to: Ty, at: &Node) -> Option<(Fix, String)> {
        let (a, b) = (self.kind(self.plain(from)), self.kind(self.plain(to)));
        if !matches!((&*a, &*b), (TyKind::Int(_), TyKind::Float(_))) || at.kind != K::Binary || at.word(f::BINARY_OP) != Some("div") || self.cx.def(self.owner).derived {
            return None;
        }
        let how = if builtin::exact(&a, &b) { "from" } else { "round_from" };
        let (mut replace, mut shown) = (Vec::new(), Vec::new());
        for x in [at.node(f::BINARY_LHS)?, at.node(f::BINARY_RHS)?] {
            let (before, after) = if x.kind == K::LitInt && self.soft(x) { (String::new(), ".0") } else { (format!("{}.{how}(", self.show(to)), ")") };
            shown.push(format!("{before}{}{after}", short(x)));
            let (start, end) = (x.span.start as usize, x.span.end as usize);
            replace.push(Replacement { start, end: start, text: before });
            replace.push(Replacement { start: end, end, text: after.into() });
        }
        replace.retain(|r| !r.text.is_empty());
        let fix = Fix { title: format!("write `{}`", shown.join(" / ")), grade: Grade::Review, replace };
        Some((fix, "a division of whole numbers drops the rest; convert both sides first to keep it".into()))
    }

    /// A literal of one character in the quotes of another type: `'a'` for a byte, `"a"` or `b'a'` for a
    /// character, or both ends of a range pattern. And null, where a pointer is expected.
    pub fn other_literal(&self, to: Ty, at: &Node) -> Option<Fix> {
        let to = self.plain(to);
        let null = match &*self.kind(to) {
            TyKind::Ptr(_) => Some("Ptr.null()"),
            TyKind::PtrMut(_) => Some("PtrMut.null()"),
            _ => None,
        };
        let written = self.cx.modules[self.module()].text.get(at.span.start as usize..at.span.end as usize);
        let text = match at.kind {
            _ if null.is_some() && matches!(written, Some("0" | "Option.none")) => null?.to_string(),
            K::PatRange => {
                let end = |x| self.requoted(at.text(x)?, to);
                format!("{}{}{}", end(f::PAT_RANGE_LO)?, if at.flag(f::PAT_RANGE_INCLUSIVE) { "..=" } else { ".." }, end(f::PAT_RANGE_HI)?)
            }
            K::PatLit => self.requoted(at.text(f::PAT_LIT_VALUE)?, to)?,
            K::LitChar => self.requoted(at.text(f::LIT_CHAR_VALUE)?, to)?,
            K::LitStr => self.requoted(at.text(f::LIT_STR_VALUE)?, to)?,
            K::LitBytes => self.requoted(at.text(f::LIT_BYTES_VALUE)?, to)?,
            K::LitInt => self.requoted(at.text(f::LIT_INT_VALUE)?, to)?,
            _ => return None,
        };
        let replace = vec![Replacement { start: at.span.start as usize, end: at.span.end as usize, text: text.clone() }];
        (!self.cx.def(self.owner).derived).then(|| Fix { title: format!("write `{text}`"), grade: Grade::Auto, replace })
    }

    /// The literal of type `to` for the same single character.
    fn requoted(&self, lexeme: &str, to: Ty) -> Option<String> {
        let quoted = lexeme.strip_prefix('b').unwrap_or(lexeme);
        if !quoted.starts_with(['\'', '"']) {
            return None;
        }
        let inside = &quoted[1..quoted.len() - 1];
        let text = unescape_text(inside)?;
        let mut chars = text.chars();
        let c = chars.next().filter(|_| chars.next().is_none())?;
        let inside = if inside == "'" { "\\'" } else { inside };
        let (new, same) = match &*self.kind(to) {
            TyKind::Int(Int::U(8)) => {
                let new = format!("b'{inside}'");
                let same = byte_literal(&new).map(char::from) == Some(c);
                (new, same)
            }
            TyKind::Char => (format!("'{inside}'"), c.is_ascii() || quoted == lexeme),
            _ => return None,
        };
        (same && new != lexeme).then_some(new)
    }

    /// The conversions that there are, in the place of a call `whole` of one that there is not.
    pub fn other_conversions(&self, from: Ty, to: Ty, value: &Node, whole: &Node) -> Vec<Fix> {
        // A pointer has one address, and nothing gets lost.
        let certain = matches!(&*self.kind(self.plain(from)), TyKind::Ptr(_) | TyKind::PtrMut(_));
        let grade = |c: &Change| if certain { c.grade } else { Grade::Review };
        self.changes(from, to, value).into_iter().filter_map(|c| self.fix(whole, Change { grade: grade(&c), ..c })).collect()
    }

    /// Reports that a borrow is assigned to where what is behind it is meant.
    pub fn missing_star(&self, at: &Node, message: String) {
        self.report_fixed("TYP-3", at, message, None, self.fix(at, around(at, "*", "")).into_iter().collect());
    }

    /// Lets a type parameter of this module take borrows. What that means for the function is left to whoever
    /// wrote it.
    pub fn as_reference(&self, of: DefId, p: &GParam) -> Option<Fix> {
        let start = p.node.filter(|_| self.cx.def(of).module == self.module())?.span.start as usize;
        Some(Fix { title: format!("let `{0}` take borrows: write `ref {0}`", p.name), grade: Grade::Review, replace: vec![Replacement { start, end: start, text: "ref ".into() }] })
    }

    /// Lets the parameter of this function that has the type `name` take only what borrows nothing.
    pub fn as_static(&self, name: &str) -> Option<Fix> {
        let n = self.cx.def(self.owner).node;
        let alone = |t: &&Node| match t.list(if t.kind == K::TypePath { f::TYPE_PATH_SEGMENTS } else { return false }) {
            [s] => s.text(f::SEGMENT_NAME) == Some(name),
            _ => false,
        };
        if n.kind != K::Fn {
            return None;
        }
        let (param, t) = n.params(f::FN_PARAMS).find_map(|p| Some((p.text(f::PARAM_NAME)?, p.node(f::PARAM_TYPE).filter(alone)?)))?;
        let start = t.span.start as usize;
        Some(Fix { title: format!("write `{param}: static {name}`"), grade: Grade::Review, replace: vec![Replacement { start, end: start, text: "static ".into() }] })
    }

    /// A value of a type parameter that has to be `static`, because it is kept.
    fn kept(&self, from: Ty, to: Ty) -> Option<(Fix, String)> {
        match (&*self.kind(from), &*self.kind(to)) {
            (TyKind::Param(_, name), TyKind::Static(t)) if *t == from => Some((self.as_static(name)?, format!("what is kept must not borrow: let the parameter have the type `static {name}`"))),
            _ => None,
        }
    }

    /// Reports a borrow of a number where the number is needed.
    pub fn not_a_borrow(&self, at: &Node, message: String) {
        self.report_fixed("TYP-3", at, message, None, self.fix(at, around(at, "*", "")).into_iter().collect());
    }

    /// Reports a method that the type does not have, if what is meant has another name here. `path` is
    /// `x.name` and `call` the whole of `x.name(..)`.
    pub fn other_method(&mut self, e: &Expr, name: &str, path: &Node, call: &Node, args: &[Node]) -> bool {
        let Some(base) = path.node(f::DOT_BASE).filter(|_| !self.cx.may_exist(name)) else { return false };
        let steps: Vec<Ty> = self.derefs(e.ty).into_iter().map(|s| self.plain(s.0)).collect();
        let last = *steps.last().expect("the type itself");
        let has = |t: Ty, m: &str| self.find_method(t, m).is_some();
        let lang = |t: Ty, l: &str| matches!(&*self.kind(t), TyKind::Adt(d, _) if self.cx.is_lang(*d, l));
        let value = short(base);
        let mut hint = None;
        let mut fix = None;
        let elements = steps.iter().find_map(|t| match &*self.kind(*t) {
            TyKind::Array(x, _) => Some(*x),
            TyKind::Adt(d, x) if self.cx.is_lang(*d, "Vec") => x[0].ty(),
            _ => None,
        });
        if let Some(x) = elements {
            // A view of the elements has the methods that need only them.
            let (shared, exclusive) = (self.cx.types.mk(TyKind::Span(x)), self.cx.types.mk(TyKind::SpanMut(x)));
            fix = match name {
                "iter" | "as_slice" => self.fix(call, around(base, "", ".span()")),
                "iter_mut" | "as_mut_slice" => self.fix(call, around(base, "", ".span_mut()")),
                _ if has(shared, name) => self.fix(base, around(base, "", ".span()")),
                _ if has(exclusive, name) => self.fix(base, around(base, "", ".span_mut()")),
                _ => None,
            };
        }
        let text = self.cx.types.mk(TyKind::Str);
        if fix.is_none() && steps.iter().any(|t| lang(*t, "String")) && has(text, name) {
            fix = self.fix(base, around(base, "", ".as_str()"));
        }
        // It is a view already.
        if matches!(&*self.kind(last), TyKind::Span(_)) && matches!(name, "span" | "as_span" | "as_slice" | "as_bytes" | "iter") && args.is_empty() {
            fix = self.fix(call, around(base, "", ""));
        }
        if lang(last, "Option") && matches!(name, "unwrap" | "expect") {
            hint = Some(format!("`{value} orelse trap(\"why there is one\")` traps on `none`; `orelse` also takes another value, `return` or `fail`"));
            let reason = args.first().and_then(|a| a.node(f::ARG_VALUE)).filter(|v| v.kind == K::LitStr);
            fix = match reason {
                Some(text) => self.fix(call, self.joined(call, base, format!(" orelse trap({})", short(text)))),
                None => self.fix(call, Change { grade: Grade::Review, ..self.joined(call, base, " orelse trap(\"there is no value\")".into()) }),
            };
        }
        if matches!(name, "to_string" | "to_owned") && args.is_empty() {
            fix = if *self.kind(last) == TyKind::Str { self.fix(call, around(base, "String.from(", ")")) } else { self.formatted(last, base).and_then(|c| self.fix(call, Change { before: format!("String.format({}", c.before), after: format!("{})", c.after), ..c })) };
        }
        if fix.is_none() && hint.is_none() {
            // Another name for the same thing, or almost the same name.
            let other = match name {
                "size" | "length" | "count" => Some(("len", Grade::Auto)),
                "pop_back" => Some(("pop", Grade::Auto)),
                "as_ptr" | "as_mut_ptr" | "data" => Some(("ptr", Grade::Auto)),
                "address" | "to_address" | "as_address" | "to_usize" | "as_usize" => Some(("addr", Grade::Auto)),
                // Rust and C++ wrap around here too, without saying so.
                "fetch_add" => Some(("fetch_add_wrapping", Grade::Auto)),
                "fetch_sub" => Some(("fetch_sub_wrapping", Grade::Auto)),
                "push_back" | "append" | "add" if lang(last, "Vec") => Some(("push", Grade::Review)),
                "append" | "add" | "concat" => Some(("push_str", Grade::Review)),
                _ => None,
            };
            let known = other.filter(|(m, _)| steps.iter().any(|t| has(*t, m))).map(|(m, g)| (m.to_string(), g));
            let near = || {
                let limit = if name.len() < 5 { 1 } else { 2 };
                let names = self.cx.method_names().into_iter().map(|m| (opoka_syntax::undefined::distance(name, &m), m));
                let (_, best) = names.filter(|(d, m)| *d <= limit && steps.iter().any(|t| has(*t, m))).min()?;
                Some((best, Grade::Review))
            };
            if name == "clone" && args.is_empty() {
                fix = steps.iter().find_map(|t| self.implementing(*t, "Clone"));
            } else if let Some((other, grade)) = known.or_else(near) {
                let end = path.span.end as usize;
                let start = end - name.len();
                let written = self.cx.modules[self.module()].text.get(start..end) == Some(name);
                fix = written.then(|| Fix { title: format!("write `{other}`"), grade, replace: vec![Replacement { start, end, text: other }] });
            }
        }
        if fix.is_none() && hint.is_none() {
            return false;
        }
        let message = format!("`{}` has no method `{name}`", self.show(e.ty));
        if fix.as_ref().is_some_and(|f| f.grade == Grade::Auto) {
            hint = None;
        }
        self.report_fixed("TYP-48", path, message, hint, fix.into_iter().collect());
        true
    }

    /// A variant, a constant or a function of a type whose name is almost what somebody wrote: `MAX`
    /// for `max`, or `from_bits` for `fromBits`.
    pub fn near_associated(&mut self, t: Option<Ty>, d: DefId, name: &str, n: &Node) -> Option<Fix> {
        let mut names: Vec<String> = Vec::new();
        if d.0 != u32::MAX && self.cx.def(d).kind == DefKind::Enum {
            names.extend(self.cx.variants(d).iter().map(|v| v.name.clone()));
        }
        if let Some(t) = t {
            let fixed = ["MIN", "MAX", "BITS", "EPSILON", "INFINITY", "NAN"].iter().filter(|c| builtin::constant(self.cx, t, c).is_some());
            names.extend(fixed.map(|c| c.to_string()));
            if matches!(&*self.kind(t), TyKind::Int(_) | TyKind::Float(_) | TyKind::Char) {
                names.extend(builtin::CONVERSIONS.map(String::from));
            }
            names.extend(self.cx.method_names().into_iter().filter(|m| self.cx.inherent(t, m).is_some()));
        } else {
            names.extend(self.cx.method_names().into_iter().filter(|m| self.member_of(d, m).is_some()));
        }
        let plain = |s: &str| s.chars().filter(|c| *c != '_').map(|c| c.to_ascii_lowercase()).collect::<String>();
        let limit = if name.len() < 5 { 1 } else { 2 };
        let same = |m: &String| plain(m) == plain(name);
        let near = |m: &String| opoka_syntax::undefined::distance(&plain(name), &plain(m));
        // What Rust calls it.
        let known = names.iter().find(|m| name == "from_raw_parts" && *m == "from_raw").cloned();
        let best = known.clone().or_else(|| names.into_iter().filter(|m| near(m) <= limit).min_by_key(|m| (near(m), m.clone())))?;
        let (grade, end) = (if same(&best) || known.is_some() { Grade::Auto } else { Grade::Review }, n.span.end as usize);
        let start = end - name.len();
        let written = self.cx.modules[self.module()].text.get(start..end) == Some(name) && !self.cx.def(self.owner).derived;
        written.then(|| Fix { title: format!("write `{best}`"), grade, replace: vec![Replacement { start, end, text: best }] })
    }

    /// `x` with something after it that binds less than what may stand around it.
    fn joined<'n>(&self, whole: &Node, at: &'n Node, after: String) -> Change<'n> {
        let text = self.cx.modules[self.module()].text;
        let (before, behind) = (text[..whole.span.start as usize].trim_end(), text[whole.span.end as usize..].trim_start());
        let alone = (before.ends_with(['=', ',', '(', ':']) || before.ends_with("return")) && behind.starts_with([';', ',', ')']);
        if alone { around(at, "", after) } else { around(at, "(", format!("{after})")) }
    }

    /// What makes a value of one type into one of another.
    fn changes<'n>(&self, from: Ty, to: Ty, at: &'n Node) -> Vec<Change<'n>> {
        use TyKind as T;
        let (from, to) = (self.plain(from), self.plain(to));
        let (a, b) = (self.kind(from), self.kind(to));
        let is = |t: Ty, name: &str| matches!(&*self.kind(t), T::Adt(d, _) if self.cx.is_lang(*d, name));
        let review = |c: Change<'n>| Change { grade: Grade::Review, ..c };
        let shown = self.show(to);
        // What is borrowed here, if a borrow is written, or else the borrow itself, and its type.
        let (inner, behind) = match &*a {
            T::Ref(x) | T::RefMut(x) => (lent(at).unwrap_or(at), Some(self.plain(*x))),
            _ => (at, None),
        };
        let has_elements = |t: Ty| matches!(&*self.kind(t), T::Array(..)) || is(t, "Vec");
        if is(to, "Args") {
            return self.formatted(from, at).into_iter().collect();
        }
        match (&*a, &*b) {
            (_, _) if builtin::exact(&a, &b) => vec![around(at, format!("{shown}.from("), ")")],
            (T::Int(_), T::Int(_)) => vec![review(around(at, format!("{shown}.truncate("), ")")), review(around(at, format!("{shown}.saturate("), ")"))],
            (T::Int(_) | T::Float(_), T::Float(_)) => vec![review(around(at, format!("{shown}.round_from("), ")"))],
            (T::Float(_), T::Int(_)) => vec![review(around(at, format!("{shown}.saturate("), ")"))],
            (T::SpanMut(x), T::Span(y)) if x == y => vec![around(at, "", ".as_span()")],
            (T::Ptr(_) | T::PtrMut(_), T::Int(Int::Usize)) => vec![around(at, "", ".addr()")],
            (T::Int(Int::Usize), T::Ptr(_)) => vec![review(around(at, "Ptr.from_address(", ")"))],
            (T::Int(Int::Usize), T::PtrMut(_)) => vec![review(around(at, "PtrMut.from_address(", ")"))],
            // For C.
            (T::Str, T::Ptr(x)) if at.kind == K::LitStr && *self.kind(*x) == T::Int(Int::U(8)) => {
                let grade = if at.text(f::LIT_STR_VALUE).is_some_and(|t| unescape_text(t).is_some_and(|t| !t.contains('\0'))) { Grade::Auto } else { Grade::Review };
                vec![Change { grade, ..around(at, "c", ".ptr()") }]
            }
            (T::Adt(..), T::Ptr(x)) if is(from, "CStr") && *self.kind(*x) == T::Int(Int::U(8)) => vec![around(at, "", ".ptr()")],
            (T::Ref(x) | T::RefMut(x), T::Ptr(y)) if self.plain(*x) == self.plain(*y) => vec![around(at, "Ptr.from(", ")")],
            (T::RefMut(x), T::PtrMut(y)) if self.plain(*x) == self.plain(*y) => vec![around(at, "PtrMut.from(", ")")],
            (T::PtrMut(x), T::Ptr(y)) if x == y => vec![around(at, "", ".as_ptr()")],
            (T::Ptr(x), T::PtrMut(y)) if x == y => vec![review(around(at, "", ".as_mut_ptr()"))],
            (T::Str, T::Adt(..)) if is(to, "String") => vec![around(at, "String.from(", ")")],
            (T::Char, T::Adt(..)) if is(to, "String") => vec![around(at, "String.format(f\"{", "}\")")],
            (T::Char, T::Str) if at.kind != K::LitChar => vec![around(at, "String.format(f\"{", "}\").as_str()")],
            (T::Adt(..), T::Adt(..)) if at.kind == K::Fstring && is(to, "String") => vec![around(at, "String.format(", ")")],
            (_, T::Str) if is(behind.unwrap_or(from), "String") => vec![around(inner, "", ".as_str()")],
            (_, T::Span(_)) if has_elements(behind.unwrap_or(from)) => vec![around(inner, "", ".span()")],
            (_, T::SpanMut(_)) if has_elements(behind.unwrap_or(from)) => vec![around(inner, "", ".span_mut()")],
            (T::Ref(_) | T::RefMut(_), _) if behind == Some(to) && lent(at).is_some() => vec![around(inner, "", "")],
            (T::Ref(_) | T::RefMut(_), _) if behind == Some(to) && self.is_copy(to) => vec![around(at, "*", "")],
            (T::Ref(_) | T::RefMut(_), _) if behind.is_some_and(|x| builtin::exact(&self.kind(x), &b)) => vec![around(at, format!("{shown}.from(*"), ")")],
            (_, T::Ref(x)) if self.plain(*x) == from => vec![around(at, "&", "")],
            (_, T::RefMut(x)) if self.plain(*x) == from => vec![around(at, "&mut ", "")],
            (T::Adt(d, x), T::Adt(e, y)) if d == e && is(to, "Option") => {
                let (Some(x), Some(y)) = (x[0].ty(), y[0].ty()) else { return Vec::new() };
                let copies = matches!(&*self.kind(self.plain(x)), T::Ref(x) if self.plain(*x) == self.plain(y) && self.is_copy(*x));
                if copies { vec![around(at, "", ".copied()")] } else { Vec::new() }
            }
            (_, T::Adt(_, x)) if is(to, "Option") => {
                let inside = x[0].ty().map(|x| self.plain(x));
                // A number without a suffix has any type of its kind.
                let literal = matches!((at.kind, inside.map(|x| self.kind(x)).as_deref()), (K::LitInt, Some(T::Int(_))) | (K::LitFloat, Some(T::Float(_))));
                if inside == Some(from) || literal { vec![around(at, "Option.some(", ")")] } else { Vec::new() }
            }
            _ => Vec::new(),
        }
    }

    /// Text and values where the parts of an f-string are expected.
    fn formatted<'n>(&self, from: Ty, at: &'n Node) -> Option<Change<'n>> {
        let text = self.cx.modules[self.module()].text.get(at.span.start as usize..at.span.end as usize)?;
        if at.kind == K::LitStr {
            // Braces in the text of another language are meant as places for values.
            let grade = if text.contains(['{', '}']) { Grade::Review } else { Grade::Auto };
            return Some(Change { grade, ..around(at, "f", "") });
        }
        let plain = self.plain(from);
        let known = self.cx.lang("Format").is_some_and(|def| self.cx.prove(&TraitRef { def, args: vec![Arg::Ty(plain)] }, &self.env).is_some());
        // An interpolation holds no braces and no other f-string (LEX-17).
        (known && !text.contains(['{', '}', '\n']) && !text.contains("f\"")).then(|| if is_tight(at) { around(at, "f\"{", "}\"") } else { around(at, "f\"{(", ")}\"") })
    }

    /// What is known when no change is certain.
    fn advice(&self, from: Ty, to: Ty, at: &Node) -> Option<String> {
        use TyKind as T;
        let value = short(at);
        if let T::Static(t) = *self.kind(to)
            && t == from
            && matches!(&*self.kind(from), T::Ref(_) | T::Span(_) | T::Str)
        {
            return Some("only what borrows static data is `static`: a literal, a borrow or view of an immutable `static`, or what `Box.leak` returns; a table can be a `static` of its own".into());
        }
        let (from, to) = (self.plain(from), self.plain(to));
        let (a, b) = (self.kind(from), self.kind(to));
        let option = |t: Ty| match &*self.kind(t) {
            T::Adt(d, x) if self.cx.is_lang(*d, "Option") => x[0].ty().map(|x| self.plain(x)),
            _ => None,
        };
        if matches!(&*b, T::Adt(d, _) if self.cx.is_lang(*d, "Args")) {
            return Some("this takes an f-string, as in `f\"{a} and {b}\"`".into());
        }
        // `&mut fn(..)` is a borrow of a pointer to a function, which holds nothing.
        if let (T::RefMut(x) | T::Ref(x), T::RefMut(y)) = (&*a, &*b)
            && matches!(&*self.kind(self.plain(*x)), T::Closure(..))
            && let T::Fn(s) | T::Callable(s) = &*self.kind(self.plain(*y))
        {
            let params: Vec<String> = s.params.iter().map(|t| self.show(*t)).collect();
            let ret = if s.ret == self.cx.types.unit() { String::new() } else { format!(" -> {}", self.show(s.ret)) };
            return Some(format!("a function that calls a closure which changes something is generic: `fn f[F: FnMut({}) effects [E]{ret}, effect E](g: &mut F) effects [E]`", params.join(", ")));
        }
        if let Some(inside) = option(from) {
            let copied = matches!(&*self.kind(inside), T::Ref(x) if self.plain(*x) == to && self.is_copy(to));
            if inside == to || copied {
                let copied = if copied { ".copied()" } else { "" };
                return Some(format!("`{value}{copied} orelse ..` unwraps it, with what to do when it is `none`"));
            }
        }
        let bytes = matches!(&*b, T::Ptr(x) if *self.kind(*x) == T::Int(Int::U(8)));
        let text = match &*a {
            T::Str => Some(format!("{value}.as_bytes()")),
            T::Adt(d, _) if self.cx.is_lang(*d, "String") => Some(format!("{value}.as_str().as_bytes()")),
            _ => None,
        };
        if let (true, Some(text)) = (bytes, text) {
            return Some(format!("a string of C ends with a zero: `let copy: alloc.c.CString = try alloc.c.CString.new({});` makes one, and `copy.ptr()` is its pointer; `{text}.ptr()` goes with a length", text.replace(".as_bytes()", "")));
        }
        if matches!(&*self.kind(from), T::Closure(..)) && to == from {
            return Some("it is kept for longer than this call: capture `x` instead of `&x`, which copies or moves it".into());
        }
        match (&*a, &*b) {
            (T::Ref(x) | T::RefMut(x), _) if self.plain(*x) == to => Some(format!("`{value}` borrows it, and a `{}` cannot be copied; take a borrow here too, or `{value}.clone()` if the type has it", self.show(to))),
            (T::Ref(x), T::RefMut(y)) if x == y => Some("a shared borrow cannot become an exclusive one; borrow the place with `&mut`".into()),
            (_, T::Dyn(_)) => None,
            (T::Callable(x) | T::Fn(x), T::Callable(y) | T::Fn(y)) if !x.effects.beyond(&y.effects).is_empty() => {
                Some(format!("it has the effects {}, and only {} are allowed here", x.effects, y.effects))
            }
            _ => builtin::conversion_hint(self.cx, from, to, &value),
        }
    }
}

/// Writes these effects into the signature of a function.
fn clause_edit(text: &str, n: &Node, all: &Effects) -> Option<Replacement> {
    if let Some(clause) = n.node(f::FN_EFFECTS) {
        let (start, end) = (clause.span.start as usize, clause.span.end as usize);
        let word = if text.get(start..)?.starts_with("effects") { "effects " } else { "" };
        return Some(Replacement { start, end, text: format!("{word}{all}") });
    }
    let end = match n.node(f::FN_FAILS) {
        Some(e) => e.span.end as usize,
        None => {
            // Behind the parameters.
            let last = n.list(f::FN_PARAMS).last().map(|p| p.span.end as usize);
            let from = last.or(n.list(f::FN_GENERICS).last().map(|g| g.span.end as usize)).unwrap_or(n.span.start as usize);
            from + text.get(from..)?.find(')')? + 1
        }
    };
    // A clause that says what is so without one is not in the tree.
    let same = text.get(end..)?.trim_start().strip_prefix("effects").and_then(|r| r.find(']'));
    let last = same.map_or(end, |_| end + text[end..].find(']').expect("just found") + 1);
    Some(Replacement { start: end, end: last, text: format!(" effects {all}") })
}

/// Writes these effects into the signature of a trait's method, which an implementation in the same module has. Only if the trait is
/// private and the method says nothing yet, because then nobody has promised less.
pub(crate) fn in_the_trait(cx: &Cx, implementation: DefId, name: &str, all: &Effects) -> Option<Replacement> {
    let m = method_of_trait(cx, implementation, name)?;
    let (t, node) = (cx.def(m).parent?, cx.def(m).node);
    let module = cx.def(t).module;
    let free = module == cx.def(implementation).module && cx.visibility(t).is_none() && node.node(f::FN_EFFECTS).is_none();
    if free { clause_edit(cx.modules[module].text, node, all) } else { None }
}

/// The method of a trait that an implementation gives its own form.
pub(crate) fn method_of_trait(cx: &Cx, implementation: DefId, name: &str) -> Option<DefId> {
    let r = (cx.def(implementation).kind == DefKind::Impl).then(|| cx.header(implementation).trait_ref.clone())??;
    cx.def(r.def).members.iter().copied().find(|m| cx.def(*m).name == name && cx.def(*m).kind == DefKind::Fn)
}
