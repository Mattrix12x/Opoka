//! Rules of form: the rules that a declaration's own tree decides, before any name is resolved and
//! any type is known. The checks are exact. They report no program that a complete compiler would
//! accept, but such a compiler finds more: these are the mistakes a tool can name at once.
//!
//! The walk uses its own stack instead of recursion, so nesting costs no call stack (TD-051).

use crate::generated::KEYWORDS;
use crate::lexer::Token;
use crate::names::{bindings, in_prelude, own_names, PRELUDE};
use crate::tree::{byte_literal, EFFECTS};
use opoka_diag::{Diagnostic, Fix, Grade, Replacement};
use opoka_tree::path::NodePath;
use opoka_tree::{field as f, Kind, Node, Value};
use Kind as K;

/// Checks a module's tree and the values of its literals. Error nodes are skipped.
pub fn check(file: &Node, tokens: &[Token], build: &crate::cfg::Build) -> Vec<Diagnostic> {
    let mut form = Form { tokens, build: build.clone(), own: own_names(file), ..Form::default() };
    let mut work = vec![file];
    while let Some(n) = work.pop() {
        form.spelled.extend(named(n).and_then(|(name, spelling)| Some((name?, spelling))));
        work.extend(n.children());
    }
    let mut steps = vec![Step::Enter(file, "", None)];
    while let Some(step) = steps.pop() {
        match step {
            Step::Enter(n, field, index) => {
                form.path.push(field, index);
                if is_declaration(field) {
                    form.outer.push(form.decl);
                    form.decl = form.path.0.len();
                }
                steps.push(Step::Leave(n, field));
                let first = steps.len();
                form.enter(n);
                children(n, &mut steps);
                steps[first..].reverse();
            }
            Step::Names(pattern) => form.bind_all(pattern),
            Step::Name(name, at) => form.bind(name, at),
            Step::Leave(n, field) => {
                form.leave(n);
                if is_declaration(field) {
                    form.decl = form.outer.pop().unwrap_or(0);
                }
                form.path.0.pop();
            }
        }
    }
    form.literals();
    form.out
}

fn is_declaration(field: &str) -> bool {
    matches!(field, "items" | "members")
}

enum Step<'t> {
    Enter(&'t Node, &'static str, Option<usize>),
    /// Brings a pattern's names into scope.
    Names(&'t Node),
    /// Brings one name into scope, which the given node binds.
    Name(&'t str, &'t Node),
    Leave(&'t Node, &'static str),
}

/// Lists what to do between entering and leaving a node, in order.
fn children<'t>(n: &'t Node, steps: &mut Vec<Step<'t>>) {
    let mut field = |i: usize| {
        let name = n.kind.info().fields[i].name;
        match &n.fields[i] {
            Value::Node(c) => steps.push(Step::Enter(c, name, None)),
            Value::List(items) => steps.extend(items.iter().enumerate().map(|(k, c)| Step::Enter(c, name, Some(k)))),
            _ => {}
        }
    };
    match n.kind {
        // The names of a loop or a handler are in scope only in what follows them.
        K::For => {
            field(f::FOR_ITER);
            field(f::FOR_PATTERN);
            field(f::FOR_BODY);
            let at = steps.len() - 2;
            steps.insert(at, Step::Names(n.node(f::FOR_PATTERN).expect("a loop has a pattern")));
        }
        K::Catch => {
            field(f::CATCH_VALUE);
            field(f::CATCH_HANDLER);
            let at = steps.len() - 1;
            steps.insert(at, Step::Name(n.text(f::CATCH_BINDER).unwrap_or("_"), n));
        }
        _ => (0..n.fields.len()).for_each(field),
    }
}

/// A function or closure around the current node.
#[derive(Default)]
struct Function<'t> {
    closure: bool,
    node: Option<&'t Node>,
    /// Whether it can fail.
    fails: bool,
    /// Its variables are `names[first..]`.
    first: usize,
    /// Variables from outside that a closure uses without capturing them, which has been said.
    missing: Vec<&'t str>,
    /// The labels of the loops around the current node.
    loops: Vec<Option<&'t str>>,
    /// Every label it has used.
    labels: Vec<&'t str>,
    /// For each `defer` block around the current node, how many loops are outside it.
    defers: Vec<usize>,
    unsafe_blocks: usize,
}

#[derive(Default)]
struct Form<'t> {
    tokens: &'t [Token],
    build: crate::cfg::Build,
    /// The names that the module declares or imports.
    own: Vec<&'t str>,
    /// What each declaration of the module calls something, and how that has to be spelled.
    spelled: Vec<(&'t str, Spelling)>,
    path: NodePath,
    /// The length of `path` at the innermost declaration, and at those around it.
    decl: usize,
    outer: Vec<usize>,
    functions: Vec<Function<'t>>,
    /// The variables in scope, and how many there were when each scope began.
    names: Vec<&'t str>,
    scopes: Vec<usize>,
    /// The effect parameters in scope, and how many there were at each declaration.
    effects: Vec<&'t str>,
    effect_scopes: Vec<usize>,
    /// The last statement of the innermost function that has a result.
    last_statement: Option<*const Node>,
    /// Inside a contract: whether it is an `ensures` clause, and whether there is a result.
    contract: Option<(bool, bool)>,
    /// Inside an `extern` block.
    foreign: bool,
    out: Vec<Diagnostic>,
}

impl<'t> Form<'t> {
    fn error(&mut self, code: &'static str, at: &Node, message: impl Into<String>) -> &mut Diagnostic {
        let mut d = Diagnostic::error(code, at.span.start as usize, at.span.end as usize, message);
        d.node = Some(NodePath(self.path.0[self.decl..].to_vec()).to_string()).filter(|p| !p.is_empty());
        self.out.push(d);
        self.out.last_mut().expect("just added")
    }

    /// Reports an error at a name that a node introduces, not at the whole node.
    fn error_at_name(&mut self, code: &'static str, at: &Node, name: &str, message: String) -> &mut Diagnostic {
        let (start, end) = (at.span.start as usize, at.span.end as usize);
        let first = self.tokens.partition_point(|t| t.start < start);
        let token = self.tokens[first..].iter().take_while(|t| t.start < end).find(|t| t.text == name);
        let place = token.map_or((start, end), |t| (t.start, t.end));
        let d = self.error(code, at, message);
        (d.start, d.end) = place;
        d
    }

    // ---- scopes ----

    fn open(&mut self) {
        self.scopes.push(self.names.len());
    }

    fn close(&mut self) {
        let mark = self.scopes.pop().expect("a scope is open");
        self.names.truncate(mark);
    }

    /// Within a function, no two variables in scope have the same name (MOD-8).
    fn bind(&mut self, name: &'t str, at: &Node) {
        if name == "_" {
            return;
        }
        let first = self.functions.last().map_or(0, |x| x.first);
        if self.names[first..].contains(&name) {
            let fix = self.functions.first().and_then(|x| crate::scope::renamed(x.node?, at, name, self.tokens));
            let named = crate::scope::binding(at, name).unwrap_or(at);
            let d = self.error_at_name("MOD-8", named, name, format!("`{name}` is already the name of a variable in scope"));
            d.hint("a name stands for one variable in a function; give the new one another name");
            d.fixes.extend(fix);
        }
        self.names.push(name);
    }

    fn bind_all(&mut self, pattern: &'t Node) {
        for name in bindings(pattern) {
            self.bind(name, pattern);
        }
    }

    /// A test with `is` gives a `bool`, and no parts of the value (SYN-47).
    fn names_nothing(&mut self, n: &'t Node) {
        let pattern = n.node(f::IS_PATTERN).expect("a test has a pattern");
        for name in bindings(pattern).into_iter().filter(|x| *x != "_") {
            let known = self.names.contains(&name);
            let d = self.error_at_name("SYN-47", pattern, name, format!("`{name}` would be a new name here, and a test with `is` only says whether the value matches"));
            d.hint(match (pattern.kind == K::PatBind, known) {
                (true, _) => format!("two values are compared with `==`; an enum's variant is written with its enum, as in `Option.{name}`"),
                (_, true) => format!("write `_` for a part that does not matter; `match`, with the guard `if {name} == ..`, compares a part with a variable"),
                _ => "write `_` for a part that does not matter, and use `match` to get it".to_string(),
            });
        }
    }

    // ---- the walk ----

    fn enter(&mut self, n: &'t Node) {
        self.name_forms(n);
        match n.kind {
            K::File => self.members(n, n.list(f::FILE_ITEMS)),
            K::Trait => {
                self.generics(n.list(f::TRAIT_GENERICS));
                self.effects.push("Self");
                self.safety(n, n.flag(f::TRAIT_UNSAFE), n.text(f::TRAIT_SAFETY), false, "trait");
                self.members(n, n.list(f::TRAIT_MEMBERS));
            }
            K::Impl => {
                self.generics(n.list(f::IMPL_GENERICS));
                self.visibility(n, f::IMPL_VIS, "an impl");
                self.reason(n, n.text(f::IMPL_UNSAFE_REASON), "UNS-2");
                self.members(n, n.list(f::IMPL_MEMBERS));
            }
            K::ExternBlock => {
                self.foreign = true;
                self.abi(n, n.text(f::EXTERN_BLOCK_ABI));
                self.visibility(n, f::EXTERN_BLOCK_VIS, "an `extern` block");
                self.members(n, n.list(f::EXTERN_BLOCK_MEMBERS));
            }
            K::Struct => {
                self.generics(n.list(f::STRUCT_GENERICS));
                self.reserved_bits(n);
                self.holds_borrow(n, f::STRUCT_MODIFIER, n.list(f::STRUCT_FIELDS).iter());
            }
            K::Enum => {
                self.generics(n.list(f::ENUM_GENERICS));
                self.tags(n);
                let payloads = n.list(f::ENUM_VARIANTS).iter().filter_map(|v| v.node(f::VARIANT_PAYLOAD));
                let named = payloads.filter(|p| p.kind == K::PayloadNamed).flat_map(|p| p.list(f::PAYLOAD_NAMED_FIELDS));
                self.holds_borrow(n, f::ENUM_MODIFIER, named);
            }
            K::Union => self.generics(n.list(f::UNION_GENERICS)),
            K::TypeAlias => self.generics(n.list(f::TYPE_ALIAS_GENERICS)),
            K::Fn => {
                self.abi(n, n.text(f::FN_ABI));
                self.function(n);
            }
            K::TypeExternFn => self.abi(n, n.text(f::TYPE_EXTERN_FN_ABI)),
            K::Closure => self.closure(n),
            K::Contract => {
                let ensures = n.word(f::CONTRACT_CLAUSE) == Some("ensures");
                let result = self.contract.is_some_and(|c| c.1);
                self.contract = Some((ensures, result));
            }
            K::Effects => self.effect_names(n),
            K::Block => self.open(),
            K::Arm => {
                self.open();
                self.bind_all(n.node(f::ARM_PATTERN).expect("an arm has a pattern"));
            }
            K::Catch => self.open(),
            K::For => {
                self.enter_loop(n, n.text(f::FOR_LABEL));
                self.open();
            }
            K::While => self.enter_loop(n, n.text(f::WHILE_LABEL)),
            K::Loop => self.enter_loop(n, n.text(f::LOOP_LABEL)),
            K::Defer => {
                if let Some(x) = self.functions.last_mut() {
                    x.defers.push(x.loops.len());
                }
            }
            K::UnsafeBlock => {
                self.reason(n, n.text(f::UNSAFE_BLOCK_REASON), "UNS-2");
                if let Some(x) = self.functions.last_mut() {
                    x.unsafe_blocks += 1;
                }
            }
            K::Assign => self.place(n),
            K::ExprStmt => self.discarded(n),
            K::Return | K::CtlReturn => self.leaves_defer(n, "return"),
            K::Fail | K::CtlFail => self.fails(n),
            K::Break => self.jump(n, "break", n.text(f::BREAK_LABEL)),
            K::CtlBreak => self.jump(n, "break", n.text(f::CTL_BREAK_LABEL)),
            K::Continue => self.jump(n, "continue", n.text(f::CONTINUE_LABEL)),
            K::CtlContinue => self.jump(n, "continue", n.text(f::CTL_CONTINUE_LABEL)),
            K::Unary if n.word(f::UNARY_OP) == Some("try") => self.propagates(n),
            K::Asm => self.assembly(n),
            K::Call => {
                self.arguments(n, n.list(f::CALL_ARGS));
                self.old(n);
            }
            K::Index => self.arguments(n, n.list(f::INDEX_ARGS)),
            K::Name => self.variable(n),
            K::Is => self.names_nothing(n),
            K::PatOr => self.alternatives(n),
            K::PatRange => self.range(n),
            K::PatCtor => self.rest_last(n, n.list(f::PAT_CTOR_SUBS)),
            _ => {}
        }
        self.attributes(n);
    }

    fn leave(&mut self, n: &'t Node) {
        match n.kind {
            K::Trait | K::Impl | K::Struct | K::Enum | K::Union | K::TypeAlias => self.end_generics(),
            K::ExternBlock => self.foreign = false,
            K::Fn => {
                self.end_generics();
                self.end_function();
            }
            K::Closure => self.end_function(),
            K::Contract => self.contract = self.contract.map(|c| (false, c.1)),
            K::Block | K::Arm | K::Catch => self.close(),
            K::For => {
                self.close();
                self.leave_loop();
            }
            K::While | K::Loop => self.leave_loop(),
            K::Defer => {
                if let Some(x) = self.functions.last_mut() {
                    x.defers.pop();
                }
            }
            K::UnsafeBlock => {
                if let Some(x) = self.functions.last_mut() {
                    x.unsafe_blocks -= 1;
                }
            }
            // A variable is in scope after the statement that declares it.
            K::Let => self.bind_all(n.node(f::LET_PATTERN).expect("a `let` has a pattern")),
            K::Var => self.bind(n.text(f::VAR_NAME).unwrap_or("_"), n),
            _ => {}
        }
    }

    // ---- declarations ----

    /// What a declaration may be depends on what it is in.
    fn members(&mut self, parent: &Node, list: &'t [Node]) {
        let field = match parent.kind {
            K::File => "items",
            _ => "members",
        };
        for (i, m) in list.iter().enumerate() {
            self.path.push(field, Some(i));
            let decl = std::mem::replace(&mut self.decl, self.path.0.len());
            match m.kind {
                K::Fn => self.member_function(parent, m),
                K::Const if parent.kind != K::Trait && matches!(m.get(f::CONST_VALUE), Value::Absent) => {
                    self.error("SYN-8", m, "a constant needs a value; only a trait's constant may leave it to the implementations");
                }
                _ => {}
            }
            self.decl = decl;
            self.path.0.pop();
        }
    }

    fn member_function(&mut self, parent: &Node, n: &Node) {
        let body = n.node(f::FN_BODY).is_some();
        if !body && !matches!(parent.kind, K::Trait | K::ExternBlock) {
            self.error("SYN-14", n, "this function needs a body; only a trait's methods and foreign functions go without")
                .hint("to leave it open, write `{ return todo(\"what is missing\"); }`");
        }
        if body && parent.kind == K::ExternBlock {
            self.error("FFI-1", n, "a function in an `extern` block is defined by foreign code, so it has no body");
        }
        if parent.kind == K::Impl && parent.node(f::IMPL_TRAIT).is_some() && !n.list(f::FN_CONTRACTS).is_empty() {
            self.error("CTR-7", n, "the trait declares this method's contracts; an implementation has none of its own");
        }
        // An implementation of an unsafe method inherits the trait's obligation.
        let inherits = parent.kind == K::Impl && parent.node(f::IMPL_TRAIT).is_some();
        self.safety(n, n.flag(f::FN_UNSAFE), n.text(f::FN_SAFETY), inherits, "function");
        if is_drop(parent) && n.text(f::FN_NAME) == Some("drop") && !n.node(f::FN_EFFECTS).is_some_and(|e| e.texts(f::EFFECTS_NAMES).is_empty()) {
            // The clause that is there, or the place behind the parameters. `effects [trap]` says what is so without it, and is
            // not in the tree.
            let place = n.node(f::FN_EFFECTS).map(|e| (e.span.start as usize, e.span.end as usize)).or_else(|| {
                let end = n.list(f::FN_PARAMS).last()?.span.end as usize;
                let from = self.tokens.partition_point(|t| t.start < end);
                let close = from + self.tokens[from..].iter().position(|t| t.kind_name() == ")")?;
                let clause = self.tokens.get(close + 1).filter(|t| t.kind_name() == "effects");
                let last = clause.and_then(|_| self.tokens[close + 1..].iter().find(|t| t.kind_name() == "]"));
                let after = self.tokens[close].end;
                Some(clause.zip(last).map_or((after, after), |(a, b)| (a.start, b.end)))
            });
            let what = if place.is_some_and(|(start, end)| start == end) { "a destructor has no effects, and a function without a clause has `trap`" } else { "a destructor has no effects" };
            let d = self.error("EFF-12", n, what);
            d.hint("declare it `fn drop(&mut self) effects [] { .. }`");
            if let Some((start, end)) = place {
                let text = if start == end { " effects []" } else { "effects []" };
                d.fixes.push(Fix { title: "declare that it has no effects".into(), grade: Grade::Auto, replace: vec![Replacement { start, end, text: text.into() }] });
            }
        }
        let receiver = matches!(parent.kind, K::Trait | K::Impl);
        if !receiver && n.list(f::FN_PARAMS).first().is_some_and(|p| p.kind == K::ParamSelf) {
            self.error("SYN-12", n, "only a member of a trait or an impl takes `self`").hint("move the function into `impl TYPE { .. }`");
        }
    }

    fn visibility(&mut self, n: &Node, field: usize, what: &str) {
        if n.word(field).is_some() {
            self.error("SYN-5", n, format!("{what} has no visibility of its own; write it on the members"));
        }
    }

    /// Unsafe functions and traits state their obligation, and nothing else does (UNS-1).
    fn safety(&mut self, n: &Node, is_unsafe: bool, clause: Option<&str>, optional: bool, what: &str) {
        match (is_unsafe, clause) {
            (true, None) if !optional => {
                self.error("UNS-1", n, format!("an unsafe {what} states what makes it sound in a `safety` clause"))
                    .hint("write it after the result type, as in `-> u8 safety \"p points to a readable byte\"`");
            }
            (true, Some("\"\"")) => {
                self.error("UNS-1", n, "the `safety` clause is empty; say what must hold");
            }
            (false, Some(_)) => {
                self.error("UNS-1", n, format!("only an unsafe {what} has a `safety` clause"));
            }
            _ => {}
        }
    }

    /// Only a `ref` type has fields that hold borrows or views (TYP-28).
    fn holds_borrow<'n>(&mut self, n: &Node, modifier: usize, fields: impl Iterator<Item = &'n Node>) {
        if matches!(n.word(modifier), Some("ref" | "ref_linear")) {
            return;
        }
        for (name, ty) in fields.filter_map(|x| Some((x.text(name_field(x.kind)?)?, x.node(type_field(x.kind)?)?))) {
            if is_borrow(ty, &self.own) {
                let what = n.kind.name();
                self.error_at_name("TYP-28", n, name, format!("the field `{name}` holds a borrow or a view, so the {what} must be a `ref {what}`"))
                    .hint(format!("declare it `ref {what}`, or store an owned value such as a `String`, or write `static str` for a literal"));
            }
        }
    }

    fn reason(&mut self, n: &Node, reason: Option<&str>, code: &'static str) {
        if reason == Some("\"\"") {
            self.error(code, n, "the justification is empty; say why this is sound");
        }
    }

    /// A field named `_` reserves bits, so it needs a bit layout (SYN-7, MEM-36).
    fn reserved_bits(&mut self, n: &Node) {
        let bits = |w: &Node| w.kind == K::AttrWord && w.text(f::ATTR_WORD_NAME) == Some("bits");
        let layout = |a: &Node| a.text(f::ATTR_NAME) == Some("layout") && a.list(f::ATTR_ARGS).iter().any(bits);
        if !n.list(f::STRUCT_ATTRS).iter().any(layout) && n.list(f::STRUCT_FIELDS).iter().any(|x| x.text(f::FIELD_NAME) == Some("_")) {
            self.error("SYN-7", n, "a field is named `_` only in a struct with `@layout(bits(..))`");
        }
    }

    fn generics(&mut self, params: &'t [Node]) {
        self.effect_scopes.push(self.effects.len());
        self.effects.extend(params.iter().filter_map(|g| match g.kind {
            K::GenericEffect => g.text(f::GENERIC_EFFECT_NAME),
            K::GenericType => g.text(f::GENERIC_TYPE_NAME),
            _ => None,
        }));
    }

    fn end_generics(&mut self) {
        let mark = self.effect_scopes.pop().expect("a declaration is open");
        self.effects.truncate(mark);
    }

    fn effect_names(&mut self, n: &Node) {
        let names = n.texts(f::EFFECTS_NAMES);
        for (i, name) in names.iter().enumerate() {
            if names[..i].contains(name) {
                let mut once: Vec<&str> = Vec::new();
                names.iter().map(String::as_str).for_each(|x| if !once.contains(&x) { once.push(x) });
                let text = format!("effects [{}]", once.join(", "));
                let d = self.error("EFF-3", n, format!("`{name}` is in this list twice"));
                d.fixes.push(Fix { title: "name each effect once".into(), grade: Grade::Auto, replace: vec![Replacement { start: n.span.start as usize, end: n.span.end as usize, text }] });
                return;
            }
        }
        for name in names {
            if !EFFECTS.contains(&name.as_str()) && !self.effects.contains(&name.as_str()) {
                self.error_at_name("EFF-1", n, name, format!("`{name}` is not an effect"))
                    .hint(format!("the effects are {}, and the parameters of the declaration", EFFECTS.join(", ")));
            }
        }
    }

    // ---- functions ----

    fn function(&mut self, n: &'t Node) {
        self.generics(n.list(f::FN_GENERICS));
        self.functions.push(Function { node: Some(n), fails: n.node(f::FN_FAILS).is_some(), first: self.names.len(), ..Function::default() });
        self.open();
        self.parameters(n, n.list(f::FN_PARAMS));
        let params = n.params(f::FN_PARAMS);
        let has = |name: &str| params.clone().any(|p| if p.kind == K::ParamSelf { name == "self" } else { p.text(f::PARAM_NAME) == Some(name) });
        let own = params.clone().filter_map(|p| p.node(if p.kind == K::ParamSelf { f::PARAM_SELF_DEPS } else { f::PARAM_DEPS }));
        for d in n.node(f::FN_RET_DEPS).into_iter().chain(own) {
            for name in d.texts(f::DEPS_NAMES).iter().chain(d.texts(f::DEPS_THROUGH)) {
                if !has(name) {
                    self.error("SYN-11", n, format!("the dependence `in {name}` names no parameter"))
                        .hint("a dependence says which parameters the result borrows from, as in `-> &T in items`");
                }
            }
            // `*p` needs a borrow to look behind, or a view of things that can borrow.
            for name in d.texts(f::DEPS_THROUGH) {
                let value = params.clone().any(|p| match p.kind {
                    K::ParamSelf => name == "self" && p.word(f::PARAM_SELF_MODE) == Some("value"),
                    _ => p.text(f::PARAM_NAME) == Some(name) && p.node(f::PARAM_TYPE).is_some_and(|t| is_primitive_value(t) || t.kind != K::TypeRef && !shows_values(t) && is_borrow(t, &self.own)),
                });
                if value {
                    self.error("SYN-11", n, format!("`{name}` leads to nothing that borrows, so `in *{name}` names nothing"))
                        .hint(format!("write `in {name}`"));
                }
            }
        }
        self.dependence(n);
        self.special(n);
        if !n.list(f::FN_CONTRACTS).is_empty() {
            for name in ["result", "old"].into_iter().filter(|&x| has(x)) {
                self.error("CTR-3", n, format!("`{name}` has a meaning in contracts, so no parameter of a function with contracts is named so"));
            }
        }
        let result = n.node(f::FN_RET).is_some_and(|t| t.kind != K::TypeNever && !is_unit(t));
        self.contract = Some((false, result));
        let stmts = n.node(f::FN_BODY).filter(|_| result).map_or(&[][..], |b| b.list(f::BLOCK_STMTS));
        self.last_statement = stmts.last().map(|s| s as *const Node);
    }

    /// A result that is a borrow or a view says what it depends on (MEM-20).
    fn dependence(&mut self, n: &Node) {
        let Some(ret) = n.node(f::FN_RET) else { return };
        let clause = n.node(f::FN_RET_DEPS).is_some();
        if is_borrow(ret, &self.own) && !clause {
            let borrowed = |p: &&Node| match p.kind {
                K::ParamSelf => p.word(f::PARAM_SELF_MODE) != Some("value"),
                _ => p.node(f::PARAM_TYPE).is_some_and(|t| is_borrow(t, &self.own)),
            };
            let from: Vec<&Node> = n.params(f::FN_PARAMS).filter(borrowed).collect();
            let end = ret.span.end as usize;
            let mut fixes = Vec::new();
            // Rust would take the receiver, or else the only borrow there is.
            if let Some(p) = from.first().filter(|p| p.kind == K::ParamSelf || from.len() == 1) {
                let name = if p.kind == K::ParamSelf { "self" } else { p.text(f::PARAM_NAME).unwrap_or("") };
                let replace = vec![Replacement { start: end, end, text: format!(" in {name}") }];
                fixes.push(Fix { title: format!("borrow from `{name}`"), grade: Grade::Auto, replace });
            }
            let d = self.error("MEM-20", n, "the result is a borrow or a view, so the function says which parameters it borrows from");
            (d.start, d.end) = (ret.span.start as usize, end);
            d.fixes = fixes;
            d.hint("write `-> T in NAME`, or `-> static T` if the result borrows only static data; it is never inferred");
        }
        if clause && is_primitive_value(ret) {
            self.error("MEM-20", n, "the result borrows nothing, so it has no dependence clause");
        }
    }

    /// Functions that an attribute gives a fixed form (ATT-5, EFF-19, ATT-13).
    fn special(&mut self, n: &Node) {
        let has = |name: &str| n.list(f::FN_ATTRS).iter().any(|a| a.text(f::ATTR_NAME) == Some(name));
        if has("test") && (!n.list(f::FN_PARAMS).is_empty() || n.node(f::FN_RET).is_some_and(|r| !is_unit(r))) {
            self.error("ATT-5", n, "a test has no parameters and returns nothing");
        }
        if has("bench") && (!n.list(f::FN_PARAMS).is_empty() || n.node(f::FN_RET).is_some_and(|r| !is_unit(r))) {
            self.error("ATT-18", n, "a measurement has no parameters and returns nothing; it calls `std.bench.measure`");
        }
        if has("interrupt") && !n.node(f::FN_EFFECTS).is_some_and(|e| e.texts(f::EFFECTS_NAMES).iter().all(|x| x == "io")) {
            self.error("EFF-19", n, "an interrupt handler has at most the effect `io`, and a function without a clause has `trap`")
                .hint("declare it with `effects []` or `effects [io]`");
        }
        if has("naked") && !is_assembly(n) {
            self.error("ATT-13", n, "a naked function is its assembly and nothing else: an `extern \"c\"` function whose body is one `unsafe` block with one `asm` that does not return and has no operands but names")
                .hint("as in `unsafe(\"why\") { asm(\"b {0}\", in(sym) handler, options(noreturn)); }`");
        }
    }

    fn closure(&mut self, n: &'t Node) {
        let captures = n.list(f::CLOSURE_CAPTURES);
        for c in captures {
            let name = c.text(f::CAPTURE_NAME).unwrap_or("");
            if !self.names.contains(&name) {
                self.error("SYN-37", c, format!("there is no variable `{name}` to capture"));
            }
        }
        let first = self.names.len();
        self.functions.push(Function { closure: true, node: Some(n), fails: n.node(f::CLOSURE_FAILS).is_some(), first, ..Function::default() });
        self.open();
        for c in captures {
            self.bind(c.text(f::CAPTURE_NAME).unwrap_or("_"), c);
        }
        let params = n.list(f::CLOSURE_PARAMS);
        if params.iter().any(|p| p.kind == K::ParamSelf) {
            self.error("SYN-12", n, "a closure does not take `self`");
        }
        self.parameters(n, params);
        self.uncaptured(n, first);
    }

    /// A closure captures what it uses from outside (SYN-37). What is missing is said once for all variables.
    fn uncaptured(&mut self, n: &'t Node, first: usize) {
        let mut used: Vec<(&'t Node, &'t str, bool)> = Vec::new();
        if let Some(body) = n.node(f::CLOSURE_BODY) {
            crate::scope::uses(body, false, &mut used);
        }
        let mut missing: Vec<(&'t str, bool)> = Vec::new();
        for (_, name, changed) in &used {
            if self.names[first..].contains(name) || !self.names[..first].contains(name) {
                continue;
            }
            match missing.iter_mut().find(|m| m.0 == *name) {
                Some(m) => m.1 |= changed,
                None => missing.push((name, *changed)),
            }
        }
        let Some(&(name, _)) = missing.first() else { return };
        let at = used.iter().find(|u| u.1 == name).expect("it is used").0;
        let function = self.functions.first().and_then(|x| x.node).unwrap_or(n);
        let list: Vec<String> = missing.iter().map(|(name, changed)| crate::scope::captured(function, n, name, *changed)).collect();
        let list = list.join(", ");
        let message = match &missing[..] {
            [_] => format!("`{name}` is a variable outside the closure, and the closure does not capture it"),
            all => {
                let names: Vec<String> = all.iter().map(|m| format!("`{}`", m.0)).collect();
                let (last, others) = names.split_last().expect("there are several");
                format!("{} and {last} are variables outside the closure, and the closure does not capture them", others.join(", "))
            }
        };
        let replace = match n.list(f::CLOSURE_CAPTURES).last() {
            Some(c) => Replacement { start: c.span.end as usize, end: c.span.end as usize, text: format!(", {list}") },
            None => Replacement { start: n.span.start as usize, end: n.span.start as usize + 2, text: format!("fn [{list}]") },
        };
        let title = format!("capture {}: `fn [{}{list}]`", if missing.len() == 1 { "it" } else { "them" }, if n.list(f::CLOSURE_CAPTURES).is_empty() { "" } else { ".., " });
        let d = self.error("SYN-37", at, message);
        d.hint("`x` in the list moves or copies a variable, `&x` borrows it to read, and `&mut x` to change it; in the closure, `*x` is then what is borrowed");
        d.fixes.push(Fix { title, grade: Grade::Auto, replace: vec![replace] });
        self.functions.last_mut().expect("the closure").missing = missing.into_iter().map(|m| m.0).collect();
    }

    fn parameters(&mut self, n: &Node, params: &'t [Node]) {
        for (i, p) in params.iter().enumerate() {
            if p.kind == K::ParamSelf {
                if i > 0 {
                    self.error("SYN-12", p, "`self` is the first parameter");
                }
                self.names.push("self");
                continue;
            }
            if p.kind == K::ParamMore {
                if n.kind != K::Fn || !self.foreign {
                    self.error("FFI-7", p, "only a function of C that an `extern \"c\"` block declares takes more arguments than it names")
                        .hint("take a `Span[T]`, or a tuple");
                } else if i == 0 || i + 1 < params.len() {
                    self.error("FFI-7", p, "`...` is the last parameter, and at least one other stands before it");
                }
                continue;
            }
            let name = p.text(f::PARAM_NAME).unwrap_or("_");
            if params[..i].iter().any(|q| q.kind == K::Param && q.text(f::PARAM_NAME) == Some(name)) {
                self.error("SYN-12", n, format!("two parameters are named `{name}`"));
            } else {
                self.bind(name, p);
            }
        }
    }

    fn end_function(&mut self) {
        self.close();
        self.functions.pop();
    }

    /// A closure uses only the variables it captures (SYN-37).
    fn variable(&mut self, n: &Node) {
        let name = n.text(f::NAME_NAME).unwrap_or("");
        let in_contract = self.path.0.get(self.decl).is_some_and(|s| s.field == "contracts");
        if name == "result" && in_contract && !self.names.contains(&"result") {
            match self.contract {
                Some((false, _)) => _ = self.error("CTR-3", n, "`result` is used only in `ensures`; there is no result on entry"),
                Some((_, false)) => _ = self.error("CTR-3", n, "`result` stands for the returned value, and this function returns none"),
                _ => {}
            }
        }
        let Some(x) = self.functions.last().filter(|x| x.closure) else { return };
        if self.names[x.first..].contains(&name) || !self.names[..x.first].contains(&name) || x.missing.contains(&name) {
            return;
        }
        let d = self.error("SYN-37", n, format!("`{name}` is a variable outside the closure, and the closure does not capture it"));
        d.hint(format!("list it in the closure's captures: `fn [&{name}] (..)` borrows it, `fn [{name}] (..)` moves or copies it"));
    }

    // ---- statements ----

    /// The left side of an assignment denotes storage (SYN-17).
    fn place(&mut self, n: &Node) {
        let left = n.node(f::ASSIGN_PLACE).expect("an assignment has a left side");
        let place = match left.kind {
            K::Name | K::Dot | K::Index | K::Todo => true,
            K::Unary => left.word(f::UNARY_OP) == Some("deref"),
            _ => false,
        };
        if !place {
            self.error("SYN-17", n, "the left side of an assignment is a place: a variable, a field, an element or `*r`");
        }
    }

    /// An expression statement has type `()` or `never`, which these expressions never have (ERR-9).
    fn discarded(&mut self, n: &Node) {
        let e = n.node(f::EXPR_STMT_EXPR).expect("an expression statement has an expression");
        if gives_a_value(e) {
            // As the last statement of a function with a result, it is most likely the result.
            let last = self.last_statement == Some(n as *const Node);
            let at = e.span.start as usize;
            let d = self.error("ERR-9", n, "this statement computes a value and does nothing with it");
            if last {
                d.fixes.push(Fix { title: "return the value".into(), grade: Grade::Review, replace: vec![Replacement { start: at, end: at, text: "return ".into() }] });
            }
            if e.kind == K::Binary && e.word(f::BINARY_OP) == Some("eq") {
                d.hint("`==` compares; an assignment is written with `=`");
            } else {
                d.hint("use the value, for example with `return` or `let`, or remove the statement");
            }
        }
    }

    fn enter_loop(&mut self, n: &Node, label: Option<&'t str>) {
        let Some(x) = self.functions.last_mut() else { return };
        x.loops.push(label);
        let Some(label) = label else { return };
        let used = x.labels.contains(&label);
        x.labels.push(label);
        if used {
            self.error("SYN-21", n, format!("two loops of this function are labelled `{label}`"));
        }
    }

    fn leave_loop(&mut self) {
        if let Some(x) = self.functions.last_mut() {
            x.loops.pop();
        }
    }

    fn jump(&mut self, n: &Node, word: &str, label: Option<&str>) {
        let Some(x) = self.functions.last() else { return };
        let target = match label {
            Some(l) => x.loops.iter().rposition(|y| *y == Some(l)),
            None => x.loops.len().checked_sub(1),
        };
        match (target, label) {
            (None, Some(l)) => {
                self.error("SYN-22", n, format!("`{word} {l}` is not in a loop labelled `{l}`"));
            }
            (None, None) => {
                self.error("SYN-22", n, format!("`{word}` is not in a loop"));
            }
            (Some(t), _) if x.defers.last().is_some_and(|&outside| t < outside) => {
                self.error("SYN-23", n, format!("`{word}` would leave the deferred block"));
            }
            _ => {}
        }
    }

    fn leaves_defer(&mut self, n: &Node, word: &str) {
        if self.functions.last().is_some_and(|x| !x.defers.is_empty()) {
            self.error("SYN-23", n, format!("`{word}` would leave the deferred block"));
        }
    }

    fn fails(&mut self, n: &Node) {
        self.leaves_defer(n, "fail");
        if self.functions.last().is_some_and(|x| !x.fails) {
            self.error("SYN-22", n, "`fail` needs a function that declares its error type")
                .hint("add `fails ERROR_TYPE` after the parameters, as in `fn parse(s: str) fails ParseError -> u32`");
        }
    }

    fn propagates(&mut self, n: &Node) {
        self.leaves_defer(n, "try");
        if self.functions.last().is_none_or(|x| !x.fails) {
            self.error("ERR-4", n, "`try` passes a failure on, so it needs a function that declares `fails`")
                .hint("add `fails ERROR_TYPE` after the parameters, or handle the failure with `catch`");
        }
    }

    fn assembly(&mut self, n: &Node) {
        if self.functions.last().is_some_and(|x| x.unsafe_blocks == 0) {
            self.error("SYN-25", n, "`asm` is used only inside an `unsafe(\"reason\")` block");
        }
        for o in n.list(f::ASM_OPERANDS) {
            let class = o.text(f::ASM_OPERAND_CLASS).unwrap_or("");
            if !["in", "out", "inout", "lateout", "options"].contains(&class) {
                self.error("SYN-25", n, format!("`{class}` is not a class of operands; they are in, out, inout, lateout and options"));
            }
        }
    }

    // ---- expressions and patterns ----

    fn arguments(&mut self, n: &Node, args: &[Node]) {
        let named = args.iter().filter(|a| a.text(f::ARG_NAME).is_some()).count();
        if named > 0 && named < args.len() {
            self.error("SYN-34", n, "the arguments of a call are either all named or all positional");
        }
    }

    fn old(&mut self, n: &Node) {
        let name = n.node(f::CALL_CALLEE).filter(|c| c.kind == K::Name).and_then(|c| c.text(f::NAME_NAME));
        if name == Some("old") && self.contract.is_some_and(|c| !c.0) && self.path.0[self.decl..].first().is_some_and(|s| s.field == "contracts") {
            self.error("CTR-4", n, "`old(..)` is used only in `ensures`; in `requires`, parameters already have their values on entry");
        }
    }

    /// Every alternative binds the same names (SYN-41).
    fn alternatives(&mut self, n: &Node) {
        let sorted = |p| {
            let mut names = bindings(p);
            names.sort_unstable();
            names
        };
        let alts = n.list(f::PAT_OR_ALTS);
        let first = sorted(&alts[0]);
        if let Some(other) = alts.iter().find(|a| sorted(a) != first) {
            let shown = |v: &[&str]| if v.is_empty() { "nothing".to_string() } else { v.join(", ") };
            let (a, b) = (shown(&first), shown(&sorted(other)));
            self.error("SYN-41", n, format!("the alternatives of a pattern bind the same names; one binds {a}, another {b}"));
        }
    }

    /// A range pattern goes up (SYN-42).
    fn range(&mut self, n: &Node) {
        let bound = |field| n.text(field).and_then(whole_number);
        let (Some(lo), Some(hi)) = (bound(f::PAT_RANGE_LO), bound(f::PAT_RANGE_HI)) else { return };
        if lo > hi || lo == hi && !n.flag(f::PAT_RANGE_INCLUSIVE) {
            self.error("SYN-42", n, "this range is empty");
        }
    }

    fn rest_last(&mut self, n: &Node, subs: &[Node]) {
        if subs.iter().rev().skip(1).any(|s| s.kind == K::PatRest) {
            self.error("SYN-43", n, "`..` stands for the remaining fields, so it comes last");
        }
    }

    // ---- attributes ----

    fn attributes(&mut self, n: &Node) {
        let Some(i) = n.kind.info().fields.iter().position(|x| x.name == "attrs") else { return };
        let attrs = n.list(i);
        for (k, a) in attrs.iter().enumerate() {
            let name = a.text(f::ATTR_NAME).unwrap_or("");
            let args = a.list(f::ATTR_ARGS).len();
            let Some((_, kinds, count)) = ATTRIBUTES.iter().find(|x| x.0 == name) else {
                self.error("ATT-2", a, format!("there is no attribute `@{name}`"))
                    .hint(format!("the attributes are {}", ATTRIBUTES.map(|x| x.0).join(", ")));
                continue;
            };
            if !kinds.is_empty() && !kinds.contains(&n.kind) {
                let kinds: Vec<&str> = kinds.iter().map(|k| k.name()).collect();
                self.error("ATT-2", a, format!("`@{name}` does not apply to a {}; it applies to: {}", n.kind.name(), kinds.join(", ")));
            } else if !count.contains(&args) {
                self.error("ATT-2", a, format!("`@{name}` {}", if *count.end() == 0 { "takes no arguments" } else { "needs an argument" }))
                    .hint(format!("ATT-1 lists the attributes and their forms, such as `{}`", example(name)));
            } else if !matches!(name, "cfg" | "allow") && attrs[..k].iter().any(|b| b.text(f::ATTR_NAME) == Some(name)) {
                self.error("ATT-2", a, format!("`@{name}` is written twice"));
            } else if name == "inline" && !matches!(a.list(f::ATTR_ARGS)[0].text(f::ATTR_WORD_NAME).filter(|_| a.list(f::ATTR_ARGS)[0].kind == K::AttrWord), Some("always" | "never")) {
                self.error("ATT-11", a, "`@inline` takes `always` or `never`");
            } else if name == "derive" {
                self.derived(a);
            } else if name == "layout" {
                self.layout(n.kind, a);
            } else if name == "deprecated" && a.list(f::ATTR_ARGS)[0].kind != K::AttrStr {
                self.error("ATT-12", a, "`@deprecated` says in quotes what to use instead");
            } else if name == "encoded" && !a.list(f::ATTR_ARGS).iter().all(|w| encoded_word(n.kind, w)) {
                let message = match n.kind {
                    K::Struct | K::Enum => "`@encoded` of a type takes `camel_case`, `pascal_case`, `kebab_case` or `upper_case`",
                    K::Field => "`@encoded` of a field takes its name in quotes, `default` or `skip`",
                    _ => "`@encoded` of a variant takes its name in quotes",
                };
                self.error("ATT-16", a, message);
            } else if name == "allow" {
                let (lint, reason) = (&a.list(f::ATTR_ARGS)[0], &a.list(f::ATTR_ARGS)[1]);
                let known = lint.text(f::ATTR_WORD_NAME).filter(|_| lint.kind == K::AttrWord);
                if !known.is_some_and(|n| opoka_diag::lint::LINTS.iter().any(|l| l.name == n)) {
                    self.error("ATT-17", lint, "`@allow` takes the name of a lint and a reason").hint("`opc lint --list` shows the names, such as `unused_item`");
                } else if reason.kind != K::AttrStr || reason.text(f::ATTR_STR_VALUE).unwrap_or("").trim_matches('"').trim().is_empty() {
                    self.error("ATT-17", reason, "`@allow` needs a reason in quotes, which says why the lint is wrong here");
                }
            } else if name == "cfg"
                && let Err((p, why)) = crate::cfg::holds(&a.list(f::ATTR_ARGS)[0], &self.build)
            {
                // The part that means nothing can be deep in it.
                let d = self.error("CMP-7", &a.list(f::ATTR_ARGS)[0], why);
                (d.start, d.end) = (p.start as usize, p.end as usize);
            }
        }
    }

    /// There is one kind of foreign code (FFI-1).
    fn abi(&mut self, n: &Node, abi: Option<&str>) {
        // The library declares in this way what the compiler does itself.
        if abi.is_some_and(|a| a != "\"c\"" && (a != "\"intrinsic\"" || n.kind != K::ExternBlock)) {
            self.error("FFI-1", n, format!("there is no `extern {}`", abi.unwrap_or(""))).hint("foreign code has the form of C: `extern \"c\"`");
        }
    }

    /// A number for a variant means something only where a layout says how the tag is kept (MEM-34).
    fn tags(&mut self, n: &Node) {
        let has = |list: &[Node], name: &str| list.iter().any(|a| a.text(f::ATTR_NAME) == Some(name));
        if has(n.list(f::ENUM_ATTRS), "layout") {
            return;
        }
        for v in n.list(f::ENUM_VARIANTS) {
            if has(v.list(f::VARIANT_ATTRS), "discriminant") {
                self.error("MEM-34", v, "this enum has no layout, so nobody can see the number of a variant").hint("write `@layout(tag(u8))` above the enum");
                return;
            }
        }
    }

    /// What `@layout` can say about this kind of type (MEM-33 to MEM-36).
    fn layout(&mut self, on: K, a: &Node) {
        let w = &a.list(f::ATTR_ARGS)[0];
        let name = if w.kind == K::AttrWord { w.text(f::ATTR_WORD_NAME).unwrap_or("") } else { "" };
        let inner = if w.kind == K::AttrWord { w.list(f::ATTR_WORD_ARGS) } else { &[] };
        let number = match inner {
            [x] if x.kind == K::AttrWord => {
                let bits = x.text(f::ATTR_WORD_NAME).unwrap_or("").strip_prefix('u').and_then(|n| n.parse::<u32>().ok());
                bits.is_some_and(|n| n > 0 && n <= 128)
            }
            _ => false,
        };
        let fine = match (on, name) {
            (_, "c") => inner.is_empty(),
            (K::Struct | K::Union, "packed") => inner.is_empty(),
            (K::Struct, "bits") | (K::Enum, "tag") => number,
            _ => false,
        };
        if !fine {
            let known = match on {
                K::Struct => "a struct can have `@layout(c)`, `@layout(packed)`, or `@layout(bits(u8))` with any unsigned type",
                K::Union => "a union can have `@layout(c)` or `@layout(packed)`",
                _ => "an enum can have `@layout(c)`, or `@layout(tag(u8))` with any unsigned type",
            };
            self.error("ATT-2", a, format!("this kind of type has no such layout; {known}"));
        }
    }

    /// `@derive` implements traits from a closed list (TYP-39).
    fn derived(&mut self, a: &Node) {
        let names: Vec<&str> = a.list(f::ATTR_ARGS).iter().filter_map(|w| w.text(f::ATTR_WORD_NAME).filter(|_| w.kind == K::AttrWord)).collect();
        if let Some(i) = (0..names.len()).find(|i| names[..*i].contains(&names[*i])) {
            self.error("TYP-39", a, format!("`{}` is in this list twice", names[i]));
        }
        for w in a.list(f::ATTR_ARGS) {
            let name = if w.kind == K::AttrWord { w.text(f::ATTR_WORD_NAME).unwrap_or("") } else { "" };
            if DERIVED.contains(&name) {
                continue;
            }
            let shown = if name.is_empty() { "this".to_string() } else { format!("`{name}`") };
            let hint = match name {
                "Debug" | "Display" => "`Format` is for people and for tests; `f\"{x}\"` uses it".to_string(),
                "Send" | "Sync" => "a type is that by itself if its fields are, and with `unsafe impl` otherwise".to_string(),
                _ => format!("these can be derived: {}", DERIVED.join(", ")),
            };
            self.error("TYP-39", w, format!("{shown} is nothing that can be derived")).hint(hint);
        }
    }

    // ---- names ----

    /// Names follow the conventions for what they name (SYN-46).
    fn name_forms(&mut self, n: &Node) {
        let Some((name, form)) = named(n) else { return };
        let Some(name) = name.filter(|x| !form.fits(x)) else { return };
        let kind = n.kind;
        let fix = if kind == K::PatBind { None } else { self.renamed(n, name, &form.respell(name), form) };
        let d = self.error_at_name("SYN-46", n, name, format!("`{name}` is not in {}", form.name()));
        if kind == K::PatBind {
            d.hint("a bare name in a pattern is a new variable; a variant is written with its enum, as in `Option.none` (SYN-40)");
        } else {
            d.hint(format!("write `{}`", form.respell(name)));
            d.fixes.extend(fix);
        }
    }

    /// Another name for something, wherever this module writes it. Variants and fields stand behind a `.`, or where they are
    /// declared or given a value; other names are the same thing everywhere, as long as nothing has the new one already and the old
    /// one is no name of something else, which is spelled in another way.
    fn renamed(&self, n: &Node, old: &str, new: &str, form: Spelling) -> Option<Fix> {
        let kind = n.kind;
        let member = matches!(kind, K::Variant | K::Field | K::PayloadField);
        let is = |i: usize, name: &str| self.tokens.get(i).is_some_and(|t| t.text == name && t.kind_name() == "IDENT");
        let before = |i: usize| i.checked_sub(1).map_or("", |k| self.tokens[k].kind_name());
        let after = |i: usize| self.tokens.get(i + 1).map_or("", |t| t.kind_name());
        let meant = |i: usize| match kind {
            K::Variant => before(i) == ".",
            K::Field | K::PayloadField => before(i) == "." || after(i) == ":",
            _ => true,
        };
        if new == old || KEYWORDS.contains(&new) || !member && (0..self.tokens.len()).any(|i| is(i, new)) {
            return None;
        }
        let inside = matches!(kind, K::Param | K::Var | K::Catch | K::GenericType | K::GenericEffect | K::GenericConst | K::For | K::While | K::Loop);
        if !member && (in_prelude(old) || inside && self.own.contains(&old) || self.spelled.iter().any(|(name, other)| *name == old && *other != form)) {
            return None;
        }
        let own = (0..self.tokens.len()).find(|&i| self.tokens[i].start >= n.span.start as usize && is(i, old))?;
        let places = (0..self.tokens.len()).filter(|&i| is(i, old) && (i == own || meant(i))).map(|i| &self.tokens[i]);
        let replace: Vec<Replacement> = places.map(|t| Replacement { start: t.start, end: t.end, text: new.into() }).collect();
        (!replace.is_empty()).then(|| Fix { title: format!("write `{new}` everywhere"), grade: Grade::Auto, replace })
    }

    // ---- literals ----

    /// The values of literals, which their tokens decide (LEX-10, LEX-14).
    fn literals(&mut self) {
        for (i, t) in self.tokens.iter().enumerate() {
            let problem = match t.kind_name() {
                "INT" => integer_problem(&t.text, i > 0 && self.tokens[i - 1].kind_name() == "-").map(|m| ("LEX-10", m)),
                "STRING" | "CSTRING" | "CHAR" | "FSTRING_TEXT" => escape_problem(&t.text).map(|m| ("LEX-14", m)),
                _ => None,
            };
            if let Some((code, message)) = problem {
                self.out.push(Diagnostic::error(code, t.start, t.end, message));
            }
        }
    }
}

/// Whether a function consists of one block of assembly that refers to nothing but names.
fn is_assembly(n: &Node) -> bool {
    fn only(b: &Node) -> Option<&Node> {
        if let [one] = b.list(f::BLOCK_STMTS) { Some(one) } else { None }
    }
    let block = n.node(f::FN_BODY).and_then(only).filter(|s| s.kind == K::UnsafeBlock);
    let asm = block.and_then(|b| b.node(f::UNSAFE_BLOCK_BODY).and_then(only)).filter(|s| s.kind == K::Asm);
    let options = |o: &Node| o.text(f::ASM_OPERAND_CLASS) == Some("options");
    n.text(f::FN_ABI) == Some("\"c\"") && asm.is_some_and(|a| {
        let operands = a.list(f::ASM_OPERANDS);
        operands.iter().any(|o| options(o) && o.texts(f::ASM_OPERAND_WORDS).iter().any(|w| w == "noreturn"))
            && operands.iter().all(|o| options(o) || o.text(f::ASM_OPERAND_CLASS) == Some("in") && o.texts(f::ASM_OPERAND_WORDS) == ["sym"])
    })
}

/// Whether a block of members implements `Drop`.
/// The name that a node declares, and how such a name is spelled.
fn named(n: &Node) -> Option<(Option<&str>, Spelling)> {
    let text = |field: usize| n.text(field);
    Some(match n.kind {
        K::Struct => (text(f::STRUCT_NAME), Spelling::Camel),
        K::Enum => (text(f::ENUM_NAME), Spelling::Camel),
        K::Union => (text(f::UNION_NAME), Spelling::Camel),
        K::Trait => (text(f::TRAIT_NAME), Spelling::Camel),
        K::TypeAlias => (text(f::TYPE_ALIAS_NAME), Spelling::Camel),
        K::AssocType => (text(f::ASSOC_TYPE_NAME), Spelling::Camel),
        K::GenericType => (text(f::GENERIC_TYPE_NAME), Spelling::Camel),
        K::GenericEffect => (text(f::GENERIC_EFFECT_NAME), Spelling::Camel),
        K::Fn => (text(f::FN_NAME), Spelling::Snake),
        K::Param => (text(f::PARAM_NAME), Spelling::Snake),
        K::Field => (text(f::FIELD_NAME), Spelling::Snake),
        K::Variant => (text(f::VARIANT_NAME), Spelling::Snake),
        K::PayloadField => (text(f::PAYLOAD_FIELD_NAME), Spelling::Snake),
        K::Var => (text(f::VAR_NAME), Spelling::Snake),
        K::PatBind => (text(f::PAT_BIND_NAME), Spelling::Snake),
        K::Catch => (text(f::CATCH_BINDER), Spelling::Snake),
        K::For => (text(f::FOR_LABEL), Spelling::Snake),
        K::While => (text(f::WHILE_LABEL), Spelling::Snake),
        K::Loop => (text(f::LOOP_LABEL), Spelling::Snake),
        K::Const => (text(f::CONST_NAME), Spelling::Upper),
        K::Static => (text(f::STATIC_NAME), Spelling::Upper),
        K::GenericConst => (text(f::GENERIC_CONST_NAME), Spelling::Upper),
        _ => return None,
    })
}

fn is_drop(parent: &Node) -> bool {
    let segments = |t: &Node| t.list(f::TYPE_PATH_SEGMENTS).iter().map(|s| s.text(f::SEGMENT_NAME).unwrap_or("").to_string()).collect::<Vec<_>>();
    parent.kind == K::Impl && parent.node(f::IMPL_TRAIT).is_some_and(|t| segments(t) == ["Drop"])
}

fn is_unit(t: &Node) -> bool {
    t.kind == K::TypeTuple && t.list(f::TYPE_TUPLE_ELEMS).is_empty()
}

/// The name and the arguments of a type that is one bare name.
fn bare(t: &Node) -> Option<(&str, &[Node])> {
    match t.list(if t.kind == K::TypePath { f::TYPE_PATH_SEGMENTS } else { return None }) {
        [s] => Some((s.text(f::SEGMENT_NAME)?, s.list(f::SEGMENT_ARGS))),
        _ => None,
    }
}

/// Whether a type is certainly a ref type (TYP-28). `own` has the names that the module declares
/// or imports, which may stand for something other than the prelude's.
fn is_borrow(t: &Node, own: &[&str]) -> bool {
    match t.kind {
        K::TypeRef => true,
        K::TypePath => bare(t).is_some_and(|(name, args)| match name {
            _ if own.contains(&name) => false,
            "str" | "Span" | "SpanMut" => true,
            "Option" | "Vec" | "Box" => args.iter().any(|a| is_borrow(a, own)),
            _ => false,
        }),
        K::TypeTuple => t.list(f::TYPE_TUPLE_ELEMS).iter().any(|e| is_borrow(e, own)),
        K::TypeArray => t.node(f::TYPE_ARRAY_ELEM).is_some_and(|e| is_borrow(e, own)),
        _ => false,
    }
}

/// Whether a type is a view whose elements may borrow something themselves.
fn shows_values(t: &Node) -> bool {
    bare(t).is_some_and(|(name, args)| matches!(name, "Span" | "SpanMut") && !args.first().is_some_and(is_primitive_value))
}

/// Whether a type is a primitive that borrows nothing.
fn is_primitive_value(t: &Node) -> bool {
    bare(t).is_some_and(|(name, _)| name != "str" && in_prelude(name) && name.starts_with(|c: char| c.is_ascii_lowercase()) && !PRELUDE.contains(&name))
}

fn name_field(kind: Kind) -> Option<usize> {
    kind.info().fields.iter().position(|x| x.name == "name")
}

fn type_field(kind: Kind) -> Option<usize> {
    kind.info().fields.iter().position(|x| x.name == "type")
}

/// Whether an expression has a type other than `()` and `never`, whatever its parts are.
fn gives_a_value(e: &Node) -> bool {
    match e.kind {
        K::LitInt | K::LitFloat | K::LitStr | K::LitBytes | K::LitCstr | K::LitChar | K::LitBool | K::Fstring => true,
        K::Binary | K::Closure | K::Array | K::ArrayRepeat => true,
        K::Tuple => !e.list(f::TUPLE_ELEMS).is_empty(),
        K::Unary => matches!(e.word(f::UNARY_OP), Some("neg" | "bitnot" | "not" | "ref" | "ref_mut")),
        K::Cond => e.node(f::COND_THEN).is_some_and(gives_a_value),
        _ => false,
    }
}

type Attribute = (&'static str, &'static [Kind], std::ops::RangeInclusive<usize>);

/// The attributes, what each applies to, and how many arguments it takes (ATT-1). No kinds means
/// every declaration, field and variant.
const ATTRIBUTES: [Attribute; 23] = [
    ("test", &[K::Fn], 0..=0),
    ("bench", &[K::Fn], 0..=0),
    ("derive", &[K::Struct, K::Union, K::Enum], 1..=usize::MAX),
    ("layout", &[K::Struct, K::Union, K::Enum], 1..=1),
    ("align", &[K::Struct, K::Union, K::Enum, K::Static, K::Fn], 1..=1),
    ("discriminant", &[K::Variant], 1..=1),
    ("cfg", &[], 1..=1),
    ("allow", &[], 2..=2),
    ("export", &[K::Fn, K::Static], 1..=1),
    ("link_name", &[K::Fn, K::Static], 1..=1),
    ("interrupt", &[K::Fn], 0..=0),
    ("entry", &[K::Fn], 0..=0),
    ("trap_handler", &[K::Fn], 0..=0),
    ("global_allocator", &[K::Static], 0..=0),
    ("section", &[K::Fn, K::Static], 1..=1),
    ("naked", &[K::Fn], 0..=0),
    ("target_feature", &[K::Fn], 1..=1),
    ("inline", &[K::Fn], 1..=1),
    ("cold", &[K::Fn], 0..=0),
    ("deprecated", &[], 1..=1),
    ("must_not_suspend", &[K::Struct, K::Enum], 1..=1),
    ("discardable", &[K::Fn], 0..=0),
    ("encoded", &[K::Struct, K::Enum, K::Field, K::Variant], 1..=2),
];

/// What `@derive` can implement (TYP-39).
const DERIVED: [&str; 11] = ["PartialEq", "Eq", "PartialOrd", "Ord", "Hash", "Clone", "Copy", "Format", "Default", "Encode", "Decode"];

fn example(attribute: &str) -> &'static str {
    match attribute {
        "derive" => "@derive(Clone, Eq)",
        "layout" => "@layout(c)",
        "align" => "@align(16)",
        "discriminant" => "@discriminant(1)",
        "cfg" => "@cfg(test)",
        "allow" => "@allow(unused_item, \"why it stays\")",
        "encoded" => "@encoded(\"name\")",
        "inline" => "@inline(always)",
        "test" | "bench" | "interrupt" | "entry" | "trap_handler" | "global_allocator" | "naked" | "cold" => "@test",
        _ => "@link_name(\"symbol\")",
    }
}

/// Whether `@encoded` of a type, a field or a variant can have this argument (ATT-16).
fn encoded_word(on: K, w: &Node) -> bool {
    let word = if w.kind == K::AttrWord { w.text(f::ATTR_WORD_NAME) } else { None };
    match on {
        K::Struct | K::Enum => matches!(word, Some("camel_case" | "pascal_case" | "kebab_case" | "upper_case")),
        K::Field => word.is_none_or(|w| matches!(w, "default" | "skip")),
        _ => word.is_none(),
    }
}

/// How names are spelled (SYN-46).
#[derive(Clone, Copy, PartialEq)]
enum Spelling {
    Camel,
    Snake,
    Upper,
}

impl Spelling {
    fn name(self) -> &'static str {
        match self {
            Spelling::Camel => "UpperCamelCase",
            Spelling::Snake => "lower_snake_case",
            Spelling::Upper => "UPPER_SNAKE_CASE",
        }
    }

    fn fits(self, name: &str) -> bool {
        let upper = |c: char| c.is_ascii_uppercase();
        match self {
            // A word of one letter can stand before another: `CStr`, `XAxis`.
            Spelling::Camel => name.starts_with(upper) && self.respell(name) == name,
            Spelling::Snake => !name.contains(upper),
            Spelling::Upper => !name.contains(|c: char| c.is_ascii_lowercase()),
        }
    }

    /// The name in this spelling: `HTTPServer` as `HttpServer`, `http_server` or `HTTP_SERVER`.
    fn respell(self, name: &str) -> String {
        let c: Vec<char> = name.chars().collect();
        let mut words: Vec<String> = vec![String::new()];
        for i in 0..c.len() {
            let after_lower = i > 0 && (c[i - 1].is_ascii_lowercase() || c[i - 1].is_ascii_digit());
            let last_capital = i > 0 && c[i - 1].is_ascii_uppercase() && c.get(i + 1).is_some_and(char::is_ascii_lowercase);
            if c[i] == '_' || c[i].is_ascii_uppercase() && (after_lower || last_capital) {
                words.push(String::new());
            }
            if c[i] != '_' {
                words.last_mut().expect("not empty").push(c[i].to_ascii_lowercase());
            }
        }
        words.retain(|w| !w.is_empty());
        match self {
            Spelling::Snake => words.join("_"),
            Spelling::Upper => words.join("_").to_ascii_uppercase(),
            Spelling::Camel => words.iter().map(|w| w[..1].to_ascii_uppercase() + &w[1..]).collect(),
        }
    }
}

/// The value of an integer, byte or character literal without a type suffix.
fn whole_number(lexeme: &str) -> Option<i128> {
    if let Some(b) = byte_literal(lexeme) {
        return Some(b as i128);
    }
    if let Some(c) = lexeme.strip_prefix('\'').and_then(|c| c.strip_suffix('\'')) {
        let mut chars = c.chars();
        return chars.next().filter(|&c| c != '\\' && chars.next().is_none()).map(|c| c as i128);
    }
    let (negative, digits) = lexeme.strip_prefix('-').map_or((false, lexeme), |d| (true, d));
    let value = i128::try_from(magnitude(digits)?).ok()?;
    Some(if negative { -value } else { value })
}

/// The value of a number's digits, if it is at most 128 bits wide.
fn magnitude(digits: &str) -> Option<u128> {
    let digits: String = digits.chars().filter(|c| *c != '_').collect();
    match digits.get(..2) {
        Some("0x") => u128::from_str_radix(&digits[2..], 16),
        Some("0o") => u128::from_str_radix(&digits[2..], 8),
        Some("0b") => u128::from_str_radix(&digits[2..], 2),
        _ => digits.parse(),
    }
    .ok()
}

/// Why an integer literal has no value: its type does not exist or is too small (LEX-10).
fn integer_problem(lexeme: &str, negated: bool) -> Option<String> {
    // No digit is an `i` or a `u`, so the first one starts the suffix, also in `_usize`.
    let suffix = lexeme.find(['i', 'u']);
    let (digits, ty) = suffix.map_or((lexeme, ""), |i| (&lexeme[..i], &lexeme[i..]));
    if ty.is_empty() {
        return magnitude(digits).is_none().then(|| "this number does not fit any integer type".to_string());
    }
    if !in_prelude(ty) {
        return Some(format!("there is no type `{ty}`; integer types are 1 to 128 bits wide"));
    }
    let bits: u32 = ty[1..].parse().unwrap_or(64); // `usize` and `isize` have at most 64 bits
    let signed = ty.starts_with('i');
    let most = if signed { (1u128 << (bits - 1)) - !negated as u128 } else { u128::MAX >> (128 - bits) };
    (magnitude(digits).is_none_or(|v| v > most)).then(|| format!("this number does not fit in `{ty}`"))
}

/// Why an escape has no value (LEX-14).
fn escape_problem(lexeme: &str) -> Option<String> {
    let mut rest = lexeme;
    while let Some(i) = rest.find('\\') {
        let escape = &rest[i + 1..];
        if let Some(hex) = escape.strip_prefix('x') {
            if hex.get(..2).and_then(|h| u8::from_str_radix(h, 16).ok()).is_some_and(|v| v > 0x7f) {
                return Some(format!("`\\x{}` is above 7f, which only a byte string can hold; write `\\u{{..}}` for a character", &hex[..2]));
            }
        } else if let Some(hex) = escape.strip_prefix("u{") {
            let digits = hex.split('}').next().unwrap_or("");
            if u32::from_str_radix(digits, 16).ok().is_none_or(|v| char::from_u32(v).is_none()) {
                return Some(format!("`\\u{{{digits}}}` is not a Unicode scalar value"));
            }
        }
        // The character after the backslash is part of the escape.
        rest = escape.get(escape.chars().next().map_or(0, char::len_utf8)..).unwrap_or("");
    }
    None
}
