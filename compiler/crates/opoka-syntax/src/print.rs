//! The canonical printer: OP-Tree to OP-Text (chapter 03 §9, REP-19).
//!
//! The printer writes exactly the parentheses the grammar requires (CAN-8): `level` and the
//! operand requirements in `binary` mirror the expression rules of `opoka.ebnf`. Layout is left to
//! `layout`: a construct that does not fit in 100 columns is broken at its outermost list (CAN-6).
//! The printer expects a tree that passes `Node::validate`.
//!
//! There is one small function per kind of node, because the printer recurses once per level of
//! the tree and a frame holds the locals of every arm of a `match`.

use crate::layout::Layout;
use opoka_tree::{field as f, Kind, Node, Value};

/// The line width (CAN-6) and the indentation step (CAN-2).
pub const WIDTH: usize = 100;
pub const STEP: usize = 4;
/// Wide enough for any text to stay on one line.
const UNLIMITED: usize = isize::MAX as usize;

/// The canonical text of a module. It ends with one LF unless the module is empty (CAN-2).
pub fn print(file: &Node) -> String {
    let mut out = print_fragment(file);
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// The canonical text of any node, as written at the start of a line without indentation.
pub fn print_fragment(node: &Node) -> String {
    render(node, WIDTH)
}

/// The canonical text of a node on one line, however long, as DeclPaths name types (REP-8).
pub fn print_flat(node: &Node) -> String {
    render(node, UNLIMITED)
}

fn render(node: &Node, width: usize) -> String {
    let mut p = Printer::default();
    p.any(node);
    p.out.render(width, STEP)
}

// Expression levels, loosest first. A node can stand where its level is at least the level the
// position requires; otherwise it is parenthesised.
const L_TAIL: u8 = 0; // `orelse`, `catch`
const L_COND: u8 = 1; // `a ? b : c`
const L_LOGIC: u8 = 2; // `and`, `or`
const L_NOT: u8 = 3; // `not a`
const L_CMP: u8 = 4; // comparisons, ranges, bitwise operators, shifts
const L_ADD: u8 = 5;
const L_MUL: u8 = 6;
const L_UNARY: u8 = 7;
const L_POSTFIX: u8 = 8; // postfix and primary expressions

fn level(n: &Node) -> u8 {
    match n.kind {
        Kind::Orelse | Kind::Catch => L_TAIL,
        Kind::Cond => L_COND,
        Kind::Is => L_CMP,
        Kind::Unary if n.word(f::UNARY_OP) == Some("not") => L_NOT,
        Kind::Unary => L_UNARY,
        Kind::Binary => match n.word(f::BINARY_OP).unwrap_or("") {
            "and" | "or" => L_LOGIC,
            "add" | "sub" => L_ADD,
            "mul" | "div" | "rem" => L_MUL,
            _ => L_CMP,
        },
        Kind::Match | Kind::CtlFail | Kind::CtlReturn | Kind::CtlBreak | Kind::CtlContinue => L_TAIL,
        _ => L_POSTFIX,
    }
}

fn binary_symbol(op: &str) -> &'static str {
    match op {
        "mul" => "*",
        "div" => "/",
        "rem" => "%",
        "add" => "+",
        "sub" => "-",
        "bitand" => "&",
        "bitor" => "|",
        "bitxor" => "^",
        "shl" => "<<",
        "shr" => ">>",
        "eq" => "==",
        "ne" => "!=",
        "lt" => "<",
        "le" => "<=",
        "gt" => ">",
        "ge" => ">=",
        "range" => "..",
        "range_incl" => "..=",
        "and" => "and",
        "or" => "or",
        other => unreachable!("binary operator {other}"),
    }
}

fn assign_symbol(op: &str) -> &'static str {
    match op {
        "set" => "=",
        "add" => "+=",
        "sub" => "-=",
        "mul" => "*=",
        "div" => "/=",
        "rem" => "%=",
        "and" => "&=",
        "or" => "|=",
        "xor" => "^=",
        "shl" => "<<=",
        "shr" => ">>=",
        other => unreachable!("assignment operator {other}"),
    }
}

fn req(n: &Node, field: usize) -> &Node {
    n.node(field).unwrap_or_else(|| panic!("{} has no {}: validate the tree first", n.kind.name(), n.kind.info().fields[field].name))
}

fn name(n: &Node, field: usize) -> &str {
    n.text(field).unwrap_or("")
}

/// The last argument of a call stays on the call's line when it is a closure (CAN-6).
fn huggable(arg: &Node) -> bool {
    let Some(v) = arg.node(f::ARG_VALUE) else { return false };
    match v.kind {
        Kind::Closure => true,
        Kind::Unary => {
            matches!(v.word(f::UNARY_OP), Some("ref" | "ref_mut"))
                && v.node(f::UNARY_OPERAND).is_some_and(|o| o.kind == Kind::Closure)
        }
        _ => false,
    }
}

#[derive(Default)]
struct Printer {
    out: Layout,
}

impl Printer {
    fn t(&mut self, s: &str) {
        self.out.text(s);
    }

    /// A node with its leading and trailing comments (REP-3).
    fn any(&mut self, n: &Node) {
        if n.kind == Kind::File {
            return self.file(n);
        }
        for c in &n.trivia.leading {
            self.t(c);
            self.out.hard_line();
        }
        if !self.leaf(n) {
            self.composite(n);
        }
        if let Some(c) = &n.trivia.trailing {
            self.trailing(c);
        }
    }

    fn trailing(&mut self, comment: &str) {
        self.out.suffix(&format!(" {comment}"));
    }

    /// Prints a node that has no child nodes. Returns false for the kinds that can have some.
    fn leaf(&mut self, n: &Node) -> bool {
        use Kind as K;
        match n.kind {
            K::AttrStr => self.t(name(n, f::ATTR_STR_VALUE)),
            K::AttrInt => self.t(name(n, f::ATTR_INT_VALUE)),
            K::GenericEffect => {
                self.t("effect ");
                self.t(name(n, f::GENERIC_EFFECT_NAME));
            }
            K::Deps => {
                self.t("in ");
                let through = n.texts(f::DEPS_THROUGH).iter().map(|p| format!("*{p}"));
                let all: Vec<String> = n.texts(f::DEPS_NAMES).iter().cloned().chain(through).collect();
                match all.as_slice() {
                    [only] => self.t(only),
                    names => self.names("[", names, "]"),
                }
            }
            K::Effects => {
                self.t("effects ");
                self.names("[", n.texts(f::EFFECTS_NAMES), "]");
            }
            K::TypeNever => self.t("never"),
            K::TypeArgInt => self.t(name(n, f::TYPE_ARG_INT_VALUE)),
            K::LenInt => self.t(name(n, f::LEN_INT_VALUE)),
            K::LenPath => self.t(&n.texts(f::LEN_PATH_PATH).join(".")),
            K::Break => {
                self.jump("break", n.text(f::BREAK_LABEL));
                self.out.sep(';');
            }
            K::Continue => {
                self.jump("continue", n.text(f::CONTINUE_LABEL));
                self.out.sep(';');
            }
            K::CtlBreak => self.jump("break", n.text(f::CTL_BREAK_LABEL)),
            K::CtlContinue => self.jump("continue", n.text(f::CTL_CONTINUE_LABEL)),
            K::LitInt => self.t(name(n, f::LIT_INT_VALUE)),
            K::LitFloat => self.t(name(n, f::LIT_FLOAT_VALUE)),
            K::LitStr => self.t(name(n, f::LIT_STR_VALUE)),
            K::LitBytes => self.t(name(n, f::LIT_BYTES_VALUE)),
            K::LitCstr => self.t(name(n, f::LIT_CSTR_VALUE)),
            K::LitChar => self.t(name(n, f::LIT_CHAR_VALUE)),
            K::LitBool => self.t(if n.flag(f::LIT_BOOL_VALUE) { "true" } else { "false" }),
            K::FstrText => self.t(name(n, f::FSTR_TEXT_VALUE)),
            K::Name => self.t(name(n, f::NAME_NAME)),
            K::Capture => {
                self.t(match n.word(f::CAPTURE_MODE) {
                    Some("ref") => "&",
                    Some("ref_mut") => "&mut ",
                    _ => "",
                });
                self.t(name(n, f::CAPTURE_NAME));
            }
            K::Todo => {
                self.t("todo(");
                self.t(name(n, f::TODO_NOTE));
                self.t(")");
            }
            K::PatWild => self.t("_"),
            K::PatBind => self.t(name(n, f::PAT_BIND_NAME)),
            K::PatPath => self.t(&n.texts(f::PAT_PATH_PATH).join(".")),
            K::PatLit => self.t(name(n, f::PAT_LIT_VALUE)),
            K::PatRange => {
                self.t(name(n, f::PAT_RANGE_LO));
                self.t(if n.flag(f::PAT_RANGE_INCLUSIVE) { "..=" } else { ".." });
                self.t(name(n, f::PAT_RANGE_HI));
            }
            K::PatRest => self.t(".."),
            K::Error => self.raw_lines(name(n, f::ERROR_RAW)),
            _ => return false,
        }
        true
    }

    fn composite(&mut self, n: &Node) {
        use Kind as K;
        match n.kind {
            K::File => self.file(n),
            K::Fn => self.fn_item(n),
            K::Struct | K::Union => self.struct_item(n),
            K::Enum => self.enum_item(n),
            K::Trait => self.trait_item(n),
            K::Impl => self.impl_item(n),
            K::TypeAlias => self.type_alias(n),
            K::AssocType => self.assoc_type(n),
            K::Const => self.const_item(n),
            K::Static => self.static_item(n),
            K::Use => self.use_item(n),
            K::ExternBlock => self.extern_block(n),

            K::Attr => self.attr("@", n, f::ATTR_NAME, f::ATTR_ARGS),
            K::AttrWord => self.attr("", n, f::ATTR_WORD_NAME, f::ATTR_WORD_ARGS),
            K::GenericType => self.generic_type(n),
            K::GenericItem => {
                self.t(name(n, f::GENERIC_ITEM_BASE));
                self.t(".");
                self.t(name(n, f::GENERIC_ITEM_NAME));
                self.bounds(n.list(f::GENERIC_ITEM_BOUNDS));
                self.clause(" = ", n, f::GENERIC_ITEM_VALUE);
            }
            K::GenericConst => self.typed("const ", n, f::GENERIC_CONST_NAME, f::GENERIC_CONST_TYPE),
            K::Bound => self.bound(n),
            K::BoundSig => self.bound_sig(n),
            K::ParamSelf => self.param_self(n),
            K::Param => self.param(n),
            K::ParamMore => self.t("..."),
            K::Contract => self.contract(n),
            K::Field => self.field(n),
            K::Variant => self.variant(n),
            K::PayloadPositional => self.list("(", n.list(f::PAYLOAD_POSITIONAL_TYPES), ")"),
            K::PayloadNamed => self.list("(", n.list(f::PAYLOAD_NAMED_FIELDS), ")"),
            K::PayloadField => self.typed("", n, f::PAYLOAD_FIELD_NAME, f::PAYLOAD_FIELD_TYPE),

            K::TypePath => self.join(n.list(f::TYPE_PATH_SEGMENTS), "."),
            K::Segment => self.segment(n),
            K::TypeRef => self.type_ref(n),
            K::TypeStatic => self.prefixed("static ", n, f::TYPE_STATIC_INNER),
            K::TypeDyn => self.type_dyn(n),
            K::TypeFn => self.type_fn(n),
            K::TypeExternFn => self.type_extern_fn(n),
            K::TypeTuple => self.tuple(n.list(f::TYPE_TUPLE_ELEMS)),
            K::TypeArray => self.type_array(n),
            K::TypeArgExpr => self.braced(n, f::TYPE_ARG_EXPR_EXPR),
            K::LenExpr => self.braced(n, f::LEN_EXPR_EXPR),

            K::Block => self.body(n.list(f::BLOCK_STMTS), &n.trivia.end, None),
            K::Let => self.let_stmt(n),
            K::Var => self.var_stmt(n),
            K::Assign => self.assign(n),
            K::ExprStmt => self.expr_stmt(n),
            K::If => self.if_stmt(n),
            K::Match => self.match_stmt(n),
            K::Arm => self.arm(n),
            K::For => self.for_stmt(n),
            K::While => self.while_stmt(n),
            K::Loop => self.loop_stmt(n),
            K::Return => self.return_stmt(n),
            K::Fail => self.fail_stmt(n),
            K::Defer => self.prefixed("defer ", n, f::DEFER_BODY),
            K::UnsafeBlock => self.unsafe_block(n),
            K::Asm => self.asm(n),
            K::AsmOperand => self.asm_operand(n),

            K::Fstring => self.fstring(n),
            K::FstrInterp => self.fstr_interp(n),
            K::Dot => self.dot(n),
            K::Call => self.call(n),
            K::Index => self.index(n),
            K::Arg => self.arg(n),
            K::Unary => self.unary(n),
            K::Binary => self.binary(n),
            K::Cond => self.cond(n),
            K::Is => self.is(n),
            K::Orelse => self.orelse(n),
            K::Catch => self.catch(n),
            K::CtlFail => self.ctl_fail(n),
            K::CtlReturn => self.ctl_return(n),
            K::Closure => self.closure(n),
            K::Array => self.list("[", n.list(f::ARRAY_ELEMS), "]"),
            K::ArrayRepeat => self.array_repeat(n),
            K::Tuple => self.tuple(n.list(f::TUPLE_ELEMS)),

            K::PatCtor => self.pat_ctor(n),
            K::PatOr => self.pat_or(n),
            K::PatTuple => self.tuple(n.list(f::PAT_TUPLE_ELEMS)),
            K::PatField => self.typed("", n, f::PAT_FIELD_NAME, f::PAT_FIELD_VALUE),

            K::AttrStr | K::AttrInt | K::GenericEffect | K::Deps | K::Effects | K::TypeNever | K::TypeArgInt | K::LenInt
            | K::LenPath | K::Break | K::Continue | K::CtlBreak | K::CtlContinue | K::LitInt | K::LitFloat | K::LitStr
            | K::LitBytes | K::LitCstr | K::LitChar | K::LitBool | K::FstrText | K::Name | K::Capture | K::Todo | K::PatWild | K::PatBind
            | K::PatPath | K::PatLit | K::PatRange | K::PatRest | K::Error => unreachable!("printed by `leaf`"),
        }
    }

    // ---- modules and items ----

    fn file(&mut self, n: &Node) {
        let mut started = false;
        for c in &n.trivia.leading {
            if started {
                self.out.hard_line();
            }
            self.t(c);
            started = true;
        }
        let mut prev_use = false;
        for item in n.list(f::FILE_ITEMS) {
            let is_use = item.kind == Kind::Use;
            if started {
                self.out.hard_line();
                if !(prev_use && is_use) {
                    self.out.hard_line();
                }
            }
            self.any(item);
            started = true;
            prev_use = is_use;
        }
        let ends_after_items = !n.list(f::FILE_ITEMS).is_empty();
        for (i, c) in n.trivia.end.iter().enumerate() {
            if started {
                self.out.hard_line();
                if i == 0 && ends_after_items {
                    self.out.hard_line();
                }
            }
            self.t(c);
            started = true;
        }
    }

    fn raw_lines(&mut self, raw: &str) {
        for (i, line) in raw.split('\n').enumerate() {
            if i > 0 {
                self.out.hard_line();
            }
            self.t(line);
        }
    }

    fn attrs(&mut self, n: &Node, field: usize) {
        for a in n.list(field) {
            self.any(a);
            self.out.hard_line();
        }
    }

    fn attr(&mut self, at: &str, n: &Node, name_field: usize, args: usize) {
        self.t(at);
        self.t(name(n, name_field));
        if matches!(n.get(args), Value::List(_)) {
            self.list("(", n.list(args), ")");
        }
    }

    fn vis(&mut self, n: &Node, field: usize) {
        if let Some(v) = n.word(field) {
            self.t(if v == "ref_linear" { "ref linear" } else { v });
            self.t(" ");
        }
    }

    /// `prefix name: child`, where the child is a type or a pattern.
    fn typed(&mut self, prefix: &str, n: &Node, name_field: usize, child: usize) {
        self.t(prefix);
        self.t(name(n, name_field));
        self.t(": ");
        self.any(req(n, child));
    }

    /// `prefix child`, where the child takes no parentheses.
    fn prefixed(&mut self, prefix: &str, n: &Node, child: usize) {
        self.t(prefix);
        self.any(req(n, child));
    }

    /// `prefix child`, if the child is present.
    fn clause(&mut self, prefix: &str, n: &Node, child: usize) {
        if let Some(c) = n.node(child) {
            self.t(prefix);
            self.any(c);
        }
    }

    fn value(&mut self, n: &Node, field: usize) {
        if let Some(e) = n.node(field) {
            self.t(" = ");
            self.expr_at(e, L_TAIL);
        }
    }

    fn type_alias(&mut self, n: &Node) {
        self.attrs(n, f::TYPE_ALIAS_ATTRS);
        self.vis(n, f::TYPE_ALIAS_VIS);
        self.t("type ");
        self.t(name(n, f::TYPE_ALIAS_NAME));
        self.generics(n, f::TYPE_ALIAS_GENERICS);
        self.prefixed(" = ", n, f::TYPE_ALIAS_VALUE);
        self.out.sep(';');
    }

    fn assoc_type(&mut self, n: &Node) {
        self.attrs(n, f::ASSOC_TYPE_ATTRS);
        self.t("type ");
        if n.flag(f::ASSOC_TYPE_REF) {
            self.t("ref ");
        }
        if n.flag(f::ASSOC_TYPE_LINEAR) {
            self.t("linear ");
        }
        self.t(name(n, f::ASSOC_TYPE_NAME));
        self.bounds(n.list(f::ASSOC_TYPE_BOUNDS));
        self.out.sep(';');
    }

    fn const_item(&mut self, n: &Node) {
        self.attrs(n, f::CONST_ATTRS);
        self.vis(n, f::CONST_VIS);
        self.typed("const ", n, f::CONST_NAME, f::CONST_TYPE);
        self.value(n, f::CONST_VALUE);
        self.out.sep(';');
    }

    fn static_item(&mut self, n: &Node) {
        self.attrs(n, f::STATIC_ATTRS);
        self.vis(n, f::STATIC_VIS);
        self.typed(if n.flag(f::STATIC_MUTABLE) { "static var " } else { "static " }, n, f::STATIC_NAME, f::STATIC_TYPE);
        self.value(n, f::STATIC_VALUE);
        self.out.sep(';');
    }

    fn use_item(&mut self, n: &Node) {
        self.attrs(n, f::USE_ATTRS);
        self.vis(n, f::USE_VIS);
        self.t("use ");
        self.t(&n.texts(f::USE_PATH).join("."));
        if let Some(alias) = n.text(f::USE_ALIAS) {
            self.t(" as ");
            self.t(alias);
        }
        self.out.sep(';');
    }

    fn extern_block(&mut self, n: &Node) {
        self.attrs(n, f::EXTERN_BLOCK_ATTRS);
        self.vis(n, f::EXTERN_BLOCK_VIS);
        self.t("extern ");
        self.t(name(n, f::EXTERN_BLOCK_ABI));
        self.t(" ");
        self.body(n.list(f::EXTERN_BLOCK_MEMBERS), &n.trivia.end, None);
    }

    /// A function: the signature on one line if it fits, its parameters broken otherwise; the
    /// `safety` clause, when it does not fit, and each contract on lines of their own, with the
    /// body's brace on its own line after them (CAN-9).
    fn fn_item(&mut self, n: &Node) {
        self.attrs(n, f::FN_ATTRS);
        let contracts = n.list(f::FN_CONTRACTS);
        if let Some(reason) = n.text(f::FN_SAFETY) {
            // The signature and the clause, up to the first line break after them, decide whether
            // the clause stays on the signature's line.
            let at = self.out.open();
            self.out.by_first_line(at);
            self.fn_head(n);
            self.safety(reason);
            if contracts.is_empty() {
                match n.node(f::FN_BODY) {
                    Some(b) => {
                        self.out.line();
                        self.any(b);
                    }
                    None => self.out.sep(';'),
                }
                self.out.close();
                return;
            }
            self.out.close();
        } else {
            self.fn_head(n);
        }
        for k in contracts {
            self.out.indent();
            self.out.hard_line();
            self.any(k);
            self.out.dedent();
        }
        match n.node(f::FN_BODY) {
            Some(b) => {
                if contracts.is_empty() { self.t(" ") } else { self.out.hard_line() }
                self.any(b);
            }
            None => self.out.sep(';'),
        }
    }

    fn fn_head(&mut self, n: &Node) {
        self.vis(n, f::FN_VIS);
        if n.flag(f::FN_UNSAFE) {
            self.t("unsafe ");
        }
        if let Some(abi) = n.text(f::FN_ABI) {
            self.t("extern ");
            self.t(abi);
            self.t(" ");
        }
        self.t("fn ");
        self.t(name(n, f::FN_NAME));
        self.generics(n, f::FN_GENERICS);
        self.begin_list("(", n.list(f::FN_PARAMS), ")");
        self.clause(" fails ", n, f::FN_FAILS);
        self.clause(" ", n, f::FN_EFFECTS);
        self.clause(" -> ", n, f::FN_RET);
        self.clause(" ", n, f::FN_RET_DEPS);
        self.out.close();
    }

    /// ` safety "..."`, or the clause on its own line when the enclosing group is broken.
    fn safety(&mut self, reason: &str) {
        self.out.indent();
        self.out.line();
        self.t("safety ");
        self.t(reason);
        self.out.dedent();
    }

    fn contract(&mut self, n: &Node) {
        self.t(n.word(f::CONTRACT_CLAUSE).unwrap_or("requires"));
        self.t(" ");
        self.expr_at(req(n, f::CONTRACT_EXPR), L_TAIL);
    }

    fn struct_item(&mut self, n: &Node) {
        let is_struct = n.kind == Kind::Struct;
        let (attrs, vis, nm, generics, fields) = if is_struct {
            (f::STRUCT_ATTRS, f::STRUCT_VIS, f::STRUCT_NAME, f::STRUCT_GENERICS, f::STRUCT_FIELDS)
        } else {
            (f::UNION_ATTRS, f::UNION_VIS, f::UNION_NAME, f::UNION_GENERICS, f::UNION_FIELDS)
        };
        self.attrs(n, attrs);
        self.vis(n, vis);
        if is_struct {
            self.vis(n, f::STRUCT_MODIFIER);
        }
        self.t(if is_struct { "struct " } else { "union " });
        self.t(name(n, nm));
        self.generics(n, generics);
        self.t(" ");
        self.body(n.list(fields), &n.trivia.end, Some(','));
    }

    fn enum_item(&mut self, n: &Node) {
        self.attrs(n, f::ENUM_ATTRS);
        self.vis(n, f::ENUM_VIS);
        self.vis(n, f::ENUM_MODIFIER);
        self.t("enum ");
        self.t(name(n, f::ENUM_NAME));
        self.generics(n, f::ENUM_GENERICS);
        self.t(" ");
        self.body(n.list(f::ENUM_VARIANTS), &n.trivia.end, Some(','));
    }

    fn trait_item(&mut self, n: &Node) {
        self.attrs(n, f::TRAIT_ATTRS);
        let at = self.out.open();
        self.out.by_first_line(at);
        self.vis(n, f::TRAIT_VIS);
        if n.flag(f::TRAIT_UNSAFE) {
            self.t("unsafe ");
        }
        self.t("trait ");
        self.t(name(n, f::TRAIT_NAME));
        self.generics(n, f::TRAIT_GENERICS);
        self.bounds(n.list(f::TRAIT_SUPERTRAITS));
        match n.text(f::TRAIT_SAFETY) {
            Some(reason) => {
                self.safety(reason);
                self.out.line();
            }
            None => self.t(" "),
        }
        self.body(n.list(f::TRAIT_MEMBERS), &n.trivia.end, None);
        self.out.close();
    }

    fn impl_item(&mut self, n: &Node) {
        self.attrs(n, f::IMPL_ATTRS);
        self.vis(n, f::IMPL_VIS);
        if let Some(reason) = n.text(f::IMPL_UNSAFE_REASON) {
            self.t("unsafe(");
            self.t(reason);
            self.t(") ");
        }
        self.t("impl");
        self.generics(n, f::IMPL_GENERICS);
        self.t(" ");
        if let Some(t) = n.node(f::IMPL_TRAIT) {
            self.any(t);
            self.t(" for ");
        }
        self.any(req(n, f::IMPL_TARGET));
        self.t(" ");
        self.body(n.list(f::IMPL_MEMBERS), &n.trivia.end, None);
    }

    fn field(&mut self, n: &Node) {
        self.attrs(n, f::FIELD_ATTRS);
        self.vis(n, f::FIELD_VIS);
        self.typed("", n, f::FIELD_NAME, f::FIELD_TYPE);
    }

    fn variant(&mut self, n: &Node) {
        self.attrs(n, f::VARIANT_ATTRS);
        self.t(name(n, f::VARIANT_NAME));
        self.clause("", n, f::VARIANT_PAYLOAD);
    }

    // ---- generics, parameters and types ----

    fn generics(&mut self, n: &Node, field: usize) {
        let params = n.list(field);
        if !params.is_empty() {
            self.list("[", params, "]");
        }
    }

    fn generic_type(&mut self, n: &Node) {
        if n.flag(f::GENERIC_TYPE_REF) {
            self.t("ref ");
        }
        if n.flag(f::GENERIC_TYPE_LINEAR) {
            self.t("linear ");
        }
        self.t(name(n, f::GENERIC_TYPE_NAME));
        self.bounds(n.list(f::GENERIC_TYPE_BOUNDS));
        self.clause(" = ", n, f::GENERIC_TYPE_DEFAULT);
    }

    fn bounds(&mut self, bounds: &[Node]) {
        if !bounds.is_empty() {
            self.t(": ");
            self.join(bounds, " + ");
        }
    }

    fn bound(&mut self, n: &Node) {
        self.any(req(n, f::BOUND_PATH));
        self.clause("", n, f::BOUND_SIG);
    }

    fn bound_sig(&mut self, n: &Node) {
        self.begin_list("(", n.list(f::BOUND_SIG_PARAMS), ")");
        self.clause(" fails ", n, f::BOUND_SIG_FAILS);
        self.clause(" ", n, f::BOUND_SIG_EFFECTS);
        self.clause(" -> ", n, f::BOUND_SIG_RET);
        self.out.close();
    }

    fn param_self(&mut self, n: &Node) {
        self.t(match n.word(f::PARAM_SELF_MODE) {
            Some("ref") => "&self",
            Some("ref_mut") => "&mut self",
            _ => "self",
        });
        self.clause(" ", n, f::PARAM_SELF_DEPS);
    }

    fn param(&mut self, n: &Node) {
        self.typed("", n, f::PARAM_NAME, f::PARAM_TYPE);
        self.clause(" ", n, f::PARAM_DEPS);
    }

    fn segment(&mut self, n: &Node) {
        self.t(name(n, f::SEGMENT_NAME));
        if matches!(n.get(f::SEGMENT_ARGS), Value::List(_)) {
            self.list("[", n.list(f::SEGMENT_ARGS), "]");
        }
    }

    fn type_ref(&mut self, n: &Node) {
        let inner = req(n, f::TYPE_REF_INNER);
        self.t(if n.flag(f::TYPE_REF_MUT) {
            "&mut "
        } else if inner.kind == Kind::TypeRef {
            "& " // `&&` is not a token of Opoka (LEX-18)
        } else {
            "&"
        });
        self.any(inner);
    }

    fn type_dyn(&mut self, n: &Node) {
        self.t("dyn ");
        self.join(n.list(f::TYPE_DYN_BOUNDS), " + ");
    }

    fn type_fn(&mut self, n: &Node) {
        self.t("fn");
        self.begin_list("(", n.list(f::TYPE_FN_PARAMS), ")");
        self.clause(" fails ", n, f::TYPE_FN_FAILS);
        self.clause(" ", n, f::TYPE_FN_EFFECTS);
        self.clause(" -> ", n, f::TYPE_FN_RET);
        self.out.close();
    }

    fn type_extern_fn(&mut self, n: &Node) {
        self.t("extern ");
        self.t(name(n, f::TYPE_EXTERN_FN_ABI));
        self.t(" fn");
        self.begin_list("(", n.list(f::TYPE_EXTERN_FN_PARAMS), ")");
        self.clause(" ", n, f::TYPE_EXTERN_FN_EFFECTS);
        self.clause(" -> ", n, f::TYPE_EXTERN_FN_RET);
        self.out.close();
    }

    fn type_array(&mut self, n: &Node) {
        self.prefixed("[", n, f::TYPE_ARRAY_ELEM);
        self.prefixed("; ", n, f::TYPE_ARRAY_LEN);
        self.t("]");
    }

    fn braced(&mut self, n: &Node, field: usize) {
        self.t("{");
        self.expr_at(req(n, field), L_TAIL);
        self.t("}");
    }

    // ---- statements ----

    fn init(&mut self, n: &Node) {
        if n.kind == Kind::Match { self.any(n) } else { self.expr_at(n, L_TAIL) }
    }

    fn let_stmt(&mut self, n: &Node) {
        self.prefixed("let ", n, f::LET_PATTERN);
        self.clause(": ", n, f::LET_TYPE);
        self.t(" = ");
        self.init(req(n, f::LET_INIT));
        self.out.sep(';');
    }

    fn var_stmt(&mut self, n: &Node) {
        self.t("var ");
        self.t(name(n, f::VAR_NAME));
        self.clause(": ", n, f::VAR_TYPE);
        if let Some(i) = n.node(f::VAR_INIT) {
            self.t(" = ");
            self.init(i);
        }
        self.out.sep(';');
    }

    fn assign(&mut self, n: &Node) {
        let op = n.word(f::ASSIGN_OP).unwrap_or("set");
        self.expr_at(req(n, f::ASSIGN_PLACE), L_TAIL);
        self.t(" ");
        self.t(assign_symbol(op));
        self.t(" ");
        // Only a plain assignment takes a `match` (`assign_tail`).
        self.init(req(n, f::ASSIGN_VALUE));
        self.out.sep(';');
    }

    fn expr_stmt(&mut self, n: &Node) {
        self.expr_at(req(n, f::EXPR_STMT_EXPR), L_TAIL);
        self.out.sep(';');
    }

    fn if_stmt(&mut self, n: &Node) {
        self.t("if ");
        self.expr_at(req(n, f::IF_COND), L_TAIL);
        self.prefixed(" ", n, f::IF_THEN);
        self.clause(" else ", n, f::IF_ELSE);
    }

    fn match_stmt(&mut self, n: &Node) {
        self.t("match ");
        self.expr_at(req(n, f::MATCH_SCRUTINEE), L_TAIL);
        self.t(" ");
        self.body(n.list(f::MATCH_ARMS), &n.trivia.end, None);
    }

    fn arm(&mut self, n: &Node) {
        self.any(req(n, f::ARM_PATTERN));
        if let Some(g) = n.node(f::ARM_GUARD) {
            self.t(" if ");
            self.expr_at(g, L_TAIL);
        }
        self.t(" => ");
        let body = req(n, f::ARM_BODY);
        self.any(body);
        if !matches!(body.kind, Kind::Block | Kind::Match) {
            self.out.sep(',');
        }
    }

    fn label(&mut self, n: &Node, field: usize) {
        if let Some(l) = n.text(field) {
            self.t("label ");
            self.t(l);
            self.t(" ");
        }
    }

    fn for_stmt(&mut self, n: &Node) {
        self.label(n, f::FOR_LABEL);
        self.prefixed("for ", n, f::FOR_PATTERN);
        self.t(" in ");
        self.expr_at(req(n, f::FOR_ITER), L_TAIL);
        self.prefixed(" ", n, f::FOR_BODY);
    }

    fn while_stmt(&mut self, n: &Node) {
        self.label(n, f::WHILE_LABEL);
        self.t("while ");
        self.expr_at(req(n, f::WHILE_COND), L_TAIL);
        self.prefixed(" ", n, f::WHILE_BODY);
    }

    fn loop_stmt(&mut self, n: &Node) {
        self.label(n, f::LOOP_LABEL);
        self.prefixed("loop ", n, f::LOOP_BODY);
    }

    fn return_stmt(&mut self, n: &Node) {
        self.t("return");
        if let Some(v) = n.node(f::RETURN_VALUE) {
            self.t(" ");
            self.init(v);
        }
        self.out.sep(';');
    }

    fn fail_stmt(&mut self, n: &Node) {
        self.t("fail ");
        self.expr_at(req(n, f::FAIL_VALUE), L_TAIL);
        self.out.sep(';');
    }

    fn jump(&mut self, keyword: &str, label: Option<&str>) {
        self.t(keyword);
        if let Some(l) = label {
            self.t(" ");
            self.t(l);
        }
    }

    fn unsafe_block(&mut self, n: &Node) {
        self.t("unsafe(");
        self.t(name(n, f::UNSAFE_BLOCK_REASON));
        self.prefixed(") ", n, f::UNSAFE_BLOCK_BODY);
    }

    fn asm(&mut self, n: &Node) {
        self.t("asm");
        self.start_list("(");
        let (lines, operands) = (n.texts(f::ASM_LINES), n.list(f::ASM_OPERANDS));
        for (i, line) in lines.iter().enumerate() {
            self.elem(i, false);
            self.t(line);
        }
        for (i, op) in operands.iter().enumerate() {
            self.elem(lines.len() + i, op.trivia.blank_before);
            self.any(op);
        }
        self.end_list(lines.len() + operands.len(), ")");
        self.out.close();
        self.out.sep(';');
    }

    fn asm_operand(&mut self, n: &Node) {
        self.t(name(n, f::ASM_OPERAND_CLASS));
        self.names("(", n.texts(f::ASM_OPERAND_WORDS), ")");
        if let Some(e) = n.node(f::ASM_OPERAND_VALUE) {
            self.t(" ");
            self.expr_at(e, L_TAIL);
        }
    }

    // ---- expressions ----

    fn expr_at(&mut self, n: &Node, min: u8) {
        self.wrapped(n, level(n) < min);
    }

    fn wrapped(&mut self, n: &Node, parens: bool) {
        if parens {
            self.t("(");
            self.any(n);
            self.t(")");
        } else {
            self.any(n);
        }
    }

    /// The right-hand side of `orelse` or a `catch` handler: a control transfer or an expression.
    fn rhs(&mut self, n: &Node) {
        let transfer = matches!(n.kind, Kind::CtlFail | Kind::CtlReturn | Kind::CtlBreak | Kind::CtlContinue);
        self.wrapped(n, !transfer && level(n) < L_COND);
    }

    fn unary(&mut self, n: &Node) {
        let op = n.word(f::UNARY_OP).unwrap_or("neg");
        let operand = req(n, f::UNARY_OPERAND);
        let fits = level(operand) >= L_UNARY;
        let inner = if fits && operand.kind == Kind::Unary { operand.word(f::UNARY_OP) } else { None };
        self.t(match op {
            // `--` and `&&` are not tokens of Opoka (LEX-18), so these keep a space (CAN-5).
            "neg" if inner == Some("neg") => "- ",
            "neg" => "-",
            "bitnot" => "~",
            "deref" => "*",
            "ref" if matches!(inner, Some("ref" | "ref_mut")) => "& ",
            "ref" => "&",
            "ref_mut" => "&mut ",
            "try" => "try ",
            "await" => "await ",
            _ => "not ",
        });
        self.wrapped(operand, !fits);
    }

    /// Operands follow the grammar: arithmetic chains and the bitwise and logical chains are left
    /// associative, comparisons and shifts take one operator, and the kinds of chain do not mix.
    fn binary(&mut self, n: &Node) {
        let op = n.word(f::BINARY_OP).unwrap_or("add");
        let lhs = req(n, f::BINARY_LHS);
        let (left, right, chains) = match op {
            "mul" | "div" | "rem" => (L_MUL, L_UNARY, false),
            "add" | "sub" => (L_ADD, L_MUL, false),
            "bitand" | "bitor" | "bitxor" => (L_UNARY, L_UNARY, true),
            "shl" | "shr" => (L_UNARY, L_UNARY, false),
            "and" | "or" => (L_NOT, L_NOT, true),
            _ => (L_ADD, L_ADD, false), // comparisons and ranges
        };
        let same = chains && lhs.kind == Kind::Binary && lhs.word(f::BINARY_OP) == Some(op);
        self.wrapped(lhs, level(lhs) < left && !same);
        let space = if matches!(op, "range" | "range_incl") { "" } else { " " };
        self.t(space);
        self.t(binary_symbol(op));
        self.t(space);
        self.expr_at(req(n, f::BINARY_RHS), right);
    }

    fn is(&mut self, n: &Node) {
        self.expr_at(req(n, f::IS_VALUE), L_ADD);
        self.prefixed(" is ", n, f::IS_PATTERN);
    }

    fn cond(&mut self, n: &Node) {
        self.expr_at(req(n, f::COND_TEST), L_LOGIC);
        self.t(" ? ");
        self.expr_at(req(n, f::COND_THEN), L_LOGIC);
        self.t(" : ");
        self.expr_at(req(n, f::COND_ELSE), L_LOGIC);
    }

    fn orelse(&mut self, n: &Node) {
        self.expr_at(req(n, f::ORELSE_VALUE), L_COND);
        self.t(" orelse ");
        let rhs = req(n, f::ORELSE_RHS);
        if rhs.kind == Kind::Block { self.any(rhs) } else { self.rhs(rhs) }
    }

    fn catch(&mut self, n: &Node) {
        self.expr_at(req(n, f::CATCH_VALUE), L_COND);
        self.t(" catch ");
        self.t(name(n, f::CATCH_BINDER));
        let handler = req(n, f::CATCH_HANDLER);
        if handler.kind == Kind::Block {
            self.t(" ");
            self.any(handler);
        } else {
            self.t(" => ");
            self.rhs(handler);
        }
    }

    fn ctl_fail(&mut self, n: &Node) {
        self.t("fail ");
        self.expr_at(req(n, f::CTL_FAIL_VALUE), L_TAIL);
    }

    fn ctl_return(&mut self, n: &Node) {
        self.t("return");
        if let Some(v) = n.node(f::CTL_RETURN_VALUE) {
            self.t(" ");
            self.expr_at(v, L_TAIL);
        }
    }

    fn dot(&mut self, n: &Node) {
        let base = req(n, f::DOT_BASE);
        let member = name(n, f::DOT_MEMBER);
        // `(1).0` cannot lose its parentheses: `1.0` is a float.
        let number = base.kind == Kind::LitInt && member.starts_with(|c: char| c.is_ascii_digit());
        self.wrapped(base, number || level(base) < L_POSTFIX);
        self.t(".");
        self.t(member);
    }

    /// A call. When its last argument is a closure and everything up to the closure's body fits
    /// on the line, only the body is broken; otherwise the arguments are a list (CAN-6).
    fn call(&mut self, n: &Node) {
        self.expr_at(req(n, f::CALL_CALLEE), L_POSTFIX);
        let args = n.list(f::CALL_ARGS);
        let hug = args.last().is_some_and(huggable) && args.iter().all(|a| a.trivia.is_empty());
        let at = self.start_list("(");
        let before = self.out.hard_lines();
        for (i, a) in args.iter().enumerate() {
            self.elem(i, a.trivia.blank_before);
            // Only the last argument may hold line breaks.
            if hug && i + 1 == args.len() && self.out.hard_lines() == before {
                self.out.by_first_line(at);
            }
            self.any(a);
        }
        self.end_list(args.len(), ")");
        self.out.close();
    }

    fn index(&mut self, n: &Node) {
        self.expr_at(req(n, f::INDEX_BASE), L_POSTFIX);
        self.list("[", n.list(f::INDEX_ARGS), "]");
    }

    fn arg(&mut self, n: &Node) {
        if let Some(label) = n.text(f::ARG_NAME) {
            self.t(label);
            self.t(": ");
        }
        self.expr_at(req(n, f::ARG_VALUE), L_TAIL);
    }

    fn closure(&mut self, n: &Node) {
        self.t("fn ");
        if matches!(n.get(f::CLOSURE_CAPTURES), Value::List(_)) {
            self.list("[", n.list(f::CLOSURE_CAPTURES), "]");
            self.t(" ");
        }
        self.begin_list("(", n.list(f::CLOSURE_PARAMS), ")");
        self.clause(" fails ", n, f::CLOSURE_FAILS);
        self.clause(" ", n, f::CLOSURE_EFFECTS);
        self.clause(" -> ", n, f::CLOSURE_RET);
        self.clause(" ", n, f::CLOSURE_RET_DEPS);
        self.out.close();
        self.prefixed(" ", n, f::CLOSURE_BODY);
    }

    fn array_repeat(&mut self, n: &Node) {
        self.t("[");
        self.expr_at(req(n, f::ARRAY_REPEAT_VALUE), L_TAIL);
        self.t("; ");
        self.expr_at(req(n, f::ARRAY_REPEAT_LEN), L_TAIL);
        self.t("]");
    }

    fn fstring(&mut self, n: &Node) {
        self.t("f\"");
        for p in n.list(f::FSTRING_PARTS) {
            self.any(p);
        }
        self.t("\"");
    }

    /// An interpolation cannot hold a line break, so it is laid out on its own, on one line.
    fn fstr_interp(&mut self, n: &Node) {
        let mut inner = Printer::default();
        inner.expr_at(req(n, f::FSTR_INTERP_EXPR), L_TAIL);
        let text = inner.out.render(UNLIMITED, STEP);
        self.t("{");
        self.t(&text);
        self.t(name(n, f::FSTR_INTERP_SPEC));
        self.t("}");
    }

    // ---- patterns ----

    fn pat_ctor(&mut self, n: &Node) {
        self.t(&n.texts(f::PAT_CTOR_PATH).join("."));
        self.list("(", n.list(f::PAT_CTOR_SUBS), ")");
    }

    fn pat_or(&mut self, n: &Node) {
        for (i, alt) in n.list(f::PAT_OR_ALTS).iter().enumerate() {
            if i > 0 {
                self.t(" | ");
            }
            // A nested alternative needs parentheses: `pattern_atom` is not a pattern.
            self.wrapped(alt, alt.kind == Kind::PatOr);
        }
    }

    // ---- lists ----

    fn join(&mut self, nodes: &[Node], sep: &str) {
        for (i, x) in nodes.iter().enumerate() {
            if i > 0 {
                self.t(sep);
            }
            self.any(x);
        }
    }

    /// Opens the group of a comma-separated list: on one line if it fits, otherwise one element
    /// per line with a trailing comma (CAN-6, CAN-7).
    fn start_list(&mut self, open: &str) -> usize {
        let at = self.out.open();
        self.t(open);
        self.out.indent_if_broken();
        at
    }

    /// Starts element `i` of a list.
    fn elem(&mut self, i: usize, blank: bool) {
        if i == 0 {
            return self.out.soft_line();
        }
        self.out.sep(',');
        if blank {
            self.out.hard_line();
            self.out.hard_line();
        } else {
            self.out.line();
        }
    }

    /// Writes the end of a list of `len` elements. Its group stays open.
    fn end_list(&mut self, len: usize, close: &str) {
        if len > 0 {
            self.out.trailing_comma();
        }
        self.out.dedent();
        if len > 0 {
            self.out.soft_line();
        }
        self.t(close);
    }

    /// Writes a list and leaves its group open, for text that stays on the line of the closing
    /// delimiter, such as the clauses after a function's parameters. The list stays on one line
    /// only if that text fits there too, so a signature breaks at its parameters first (CAN-9).
    fn begin_list(&mut self, open: &str, nodes: &[Node], close: &str) {
        self.start_list(open);
        for (i, x) in nodes.iter().enumerate() {
            self.elem(i, x.trivia.blank_before);
            self.any(x);
        }
        self.end_list(nodes.len(), close);
    }

    fn list(&mut self, open: &str, nodes: &[Node], close: &str) {
        self.begin_list(open, nodes, close);
        self.out.close();
    }

    /// A tuple, whose only element, if it has one, is always followed by a comma.
    fn tuple(&mut self, nodes: &[Node]) {
        let [only] = nodes else { return self.list("(", nodes, ")") };
        self.start_list("(");
        self.elem(0, false);
        self.any(only);
        self.out.sep(',');
        self.out.dedent();
        self.out.soft_line();
        self.t(")");
        self.out.close();
    }

    fn names(&mut self, open: &str, names: &[String], close: &str) {
        self.start_list(open);
        for (i, x) in names.iter().enumerate() {
            self.elem(i, false);
            self.t(x);
        }
        self.end_list(names.len(), close);
        self.out.close();
    }

    /// A brace-delimited body, always broken: one element per line, blank lines where the tree
    /// records them, then the end comments (CAN-3, CAN-4).
    fn body(&mut self, nodes: &[Node], end: &[String], sep: Option<char>) {
        self.t("{");
        self.out.indent();
        for (i, x) in nodes.iter().enumerate() {
            self.out.hard_line();
            if i > 0 && x.trivia.blank_before {
                self.out.hard_line();
            }
            self.any(x);
            if let Some(c) = sep {
                self.out.sep(c);
            }
        }
        for c in end {
            self.out.hard_line();
            self.t(c);
        }
        self.out.dedent();
        self.out.hard_line();
        self.t("}");
    }
}
