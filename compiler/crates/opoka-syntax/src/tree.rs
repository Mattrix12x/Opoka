//! Builds OP-Tree (chapter 13) from the parser's concrete syntax tree.
//!
//! The shapes handled here are those of the grammar with list and helper rules flattened (see
//! `parser.rs`). Operator chains are folded left-associatively, grouping parentheses disappear
//! (REP-5), numeric lexemes are canonicalised (REP-6), and `use` items are sorted (REP-6). An item
//! that breaks a rule the grammar cannot express, such as a named argument whose name is not a
//! bare identifier (SYN-34), becomes an error node with a diagnostic, so no tree is ever lossy.
//!
//! The builder recurses once per level of the tree, and stops at the depth limit (REP-20). There
//! is one small function per construct, because a frame holds the locals of every arm of a
//! `match`, and the functions in the recursion return boxes.

use crate::lexer::{Comment, Token};
use crate::parser::{Cst, CstNode, ParseError, Parsed};
use opoka_tree::{field as f, FieldType, Kind, Node, Span, Value, CAT_STMT, MAX_DEPTH};

/// A problem found while building the tree: a rule the grammar cannot check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildIssue {
    /// The bytes at fault.
    pub offset: usize,
    pub end: usize,
    pub line: u32,
    pub col: u32,
    pub rule: &'static str,
    pub message: String,
}

impl std::fmt::Display for BuildIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}:{}: {} ({})", self.line, self.col, self.message, self.rule)
    }
}

type R<T> = Result<T, Box<BuildIssue>>;

pub struct Built {
    pub root: Node,
    pub issues: Vec<BuildIssue>,
}

/// Builds the module's tree. Items and members that failed to parse, or that break a rule checked
/// here, are error nodes (REP-7).
pub fn build(parsed: &Parsed, text: &str) -> Built {
    let root = &parsed.root;
    let mut b = Builder::new(&parsed.tokens, text);
    b.level = 1; // the module itself
    let items = b.declarations(&root.children, |b, n| b.item(n));
    let mut issues = std::mem::take(&mut b.issues);
    let mut file = b.node(Kind::File, root);
    file.set(f::FILE_ITEMS, Value::List(items));
    let misplaced = crate::comments::attach(&mut file, &parsed.tokens, &parsed.comments, text);
    issues.extend(misplaced.into_iter().map(|(i, message)| comment_issue(&parsed.comments[i], text, message)));
    issues.sort_by_key(|i| i.offset);
    sort_uses(&mut file);
    Built { root: file, issues }
}

fn comment_issue(c: &Comment, text: &str, message: &str) -> BuildIssue {
    let col = text[..c.start].chars().rev().take_while(|&ch| ch != '\n').count() as u32 + 1;
    BuildIssue { offset: c.start, end: c.end, line: c.line, col, rule: "LEX-5", message: message.to_string() }
}

/// Why a text could not become part of a tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FragmentError {
    Parse(ParseError),
    Build(Box<BuildIssue>),
}

impl std::fmt::Display for FragmentError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            FragmentError::Parse(e) => e.fmt(f),
            FragmentError::Build(e) => e.fmt(f),
        }
    }
}

/// Parses and builds a text that stands alone: one phrase of a grammar rule, such as an expression.
pub fn build_fragment(rule: &str, text: &str) -> Result<Node, FragmentError> {
    let fragment = crate::parser::parse_fragment(rule, text).map_err(FragmentError::Parse)?;
    let mut b = Builder::new(&fragment.tokens, text);
    let mut node = b.element(&fragment.node).and_then(|node| b.within_depth(node, 0)).map_err(FragmentError::Build)?;
    match crate::comments::attach(&mut node, &fragment.tokens, &fragment.comments, text).first() {
        Some(&(i, message)) => Err(FragmentError::Build(Box::new(comment_issue(&fragment.comments[i], text, message)))),
        None => Ok(node),
    }
}

/// Parses and builds the elements of a list: phrases of a list rule such as `arg_list`, or of a
/// repetition such as `stmt*`. They are meant for the list `field` of a `parent` node, which decides
/// where comments attach. Comments after the last element are returned separately.
pub fn build_elements(rule: &str, parent: Kind, field: usize, text: &str) -> Result<(Vec<Node>, Vec<String>), FragmentError> {
    let fragment = crate::parser::parse_fragment(rule, text).map_err(FragmentError::Parse)?;
    let mut b = Builder::new(&fragment.tokens, text);
    let mut nodes = Vec::new();
    if rule == "match_arm_list" {
        for node in b.arms(&mut b.cur(&fragment.node), true).map_err(FragmentError::Build)? {
            nodes.push(b.within_depth(node, 0).map_err(FragmentError::Build)?);
        }
    }
    for c in &fragment.node.children {
        if let Cst::Node(n) = c
            && rule != "match_arm_list" {
            b.level = 0;
            nodes.push(b.element(n).and_then(|node| b.within_depth(node, 0)).map_err(FragmentError::Build)?);
        }
    }
    let mut holder = Node::new(parent);
    holder.span = Span { start: 0, end: text.len() as u32 + 1 };
    holder.set(field, Value::List(nodes));
    if let Some(&(i, message)) = crate::comments::attach(&mut holder, &fragment.tokens, &fragment.comments, text).first() {
        return Err(FragmentError::Build(Box::new(comment_issue(&fragment.comments[i], text, message))));
    }
    let Value::List(nodes) = std::mem::replace(&mut holder.fields[field], Value::Absent) else { unreachable!() };
    let mut rest = std::mem::take(&mut holder.trivia.leading);
    rest.append(&mut holder.trivia.end);
    Ok((nodes, rest))
}

/// `use` items first, sorted by path then alias, others in source order (CAN-10, REP-6).
pub fn sort_uses(file: &mut Node) {
    if let Value::List(items) = &mut file.fields[f::FILE_ITEMS] {
        let (mut uses, rest): (Vec<Node>, Vec<Node>) = items.drain(..).partition(|n| n.kind == Kind::Use);
        uses.sort_by_key(use_key);
        items.extend(uses);
        items.extend(rest);
    }
}

fn use_key(n: &Node) -> (String, String) {
    (n.texts(f::USE_PATH).join("."), n.text(f::USE_ALIAS).unwrap_or("").to_string())
}

/// The canonical form of a numeric lexeme (CAN-12): lower-case hexadecimal digits and exponent
/// letter, and no `+` in an exponent.
pub fn canonical_number(lexeme: &str) -> String {
    if let Some(rest) = lexeme.strip_prefix("0x") {
        let (digits, suffix) = split_suffix(rest);
        return format!("0x{}{}", digits.to_ascii_lowercase(), suffix);
    }
    if lexeme.contains('.') {
        return lexeme.replace('E', "e").replace("e+", "e");
    }
    lexeme.to_string()
}

/// Splits a hexadecimal literal's digits from its `_i32`-style suffix.
fn split_suffix(rest: &str) -> (&str, &str) {
    for (i, _) in rest.match_indices('_') {
        let tail = &rest[i + 1..];
        if tail.starts_with('i') || tail.starts_with('u') {
            return (&rest[..i], &rest[i..]);
        }
    }
    (rest, "")
}

/// What `x as T` converts to.
pub const NUMBERS: &[&str] = &[
    "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize", "f32", "f64", "char",
];

/// The byte that a literal such as `b'x'` stands for (LEX-16).
pub fn byte_literal(lexeme: &str) -> Option<u8> {
    let inside = lexeme.strip_prefix("b'")?.strip_suffix('\'')?;
    Some(match inside.as_bytes() {
        [c] => *c,
        [b'\\', b'x', ..] => u8::from_str_radix(&inside[2..], 16).ok()?,
        [b'\\', b'n'] => b'\n',
        [b'\\', b'r'] => b'\r',
        [b'\\', b't'] => b'\t',
        [b'\\', b'0'] => 0,
        [b'\\', c] => *c,
        _ => return None,
    })
}

/// Whether an integer literal says its type: `7_u8` and `b'x'` do.
pub fn says_its_type(lexeme: &str) -> bool {
    lexeme.starts_with("b'") || lexeme.contains(['i', 'u'])
}

/// Whether a type parameter has a bound such as `Fn(u32)`.
pub fn takes_callables(n: &Node) -> bool {
    n.kind == Kind::GenericType && n.list(f::GENERIC_TYPE_BOUNDS).iter().any(|b| b.node(f::BOUND_SIG).is_some())
}

/// The effects of version 0.1 in canonical order (EFF-1, EFF-4).
pub const EFFECTS: [&str; 5] = ["alloc", "block", "io", "suspend", "trap"];

/// A cursor over the children of a concrete syntax node.
struct Cur<'a> {
    items: &'a [Cst],
    pos: usize,
    tokens: &'a [Token],
}

impl<'a> Cur<'a> {
    fn peek_tok(&self) -> Option<&'a Token> {
        match self.items.get(self.pos) {
            Some(Cst::Tok(i)) => Some(&self.tokens[*i as usize]),
            _ => None,
        }
    }
    fn tok(&mut self, name: &str) -> Option<&'a Token> {
        let t = self.peek_tok().filter(|t| t.kind_name() == name)?;
        self.pos += 1;
        Some(t)
    }
    fn expect(&mut self, name: &str) -> &'a Token {
        self.tok(name).unwrap_or_else(|| panic!("internal error: the grammar guarantees `{name}` here"))
    }
    fn any_tok(&mut self) -> Option<&'a Token> {
        let t = self.peek_tok()?;
        self.pos += 1;
        Some(t)
    }
    fn any_node(&mut self) -> Option<&'a CstNode> {
        match self.items.get(self.pos) {
            Some(Cst::Node(n)) => {
                self.pos += 1;
                Some(n)
            }
            _ => None,
        }
    }
    fn node(&mut self, rule: &str) -> Option<&'a CstNode> {
        match self.items.get(self.pos) {
            Some(Cst::Node(n)) if n.rule_name() == rule => self.any_node(),
            _ => None,
        }
    }
    fn expect_node(&mut self, rule: &str) -> &'a CstNode {
        self.node(rule).unwrap_or_else(|| panic!("internal error: the grammar guarantees a `{rule}` here"))
    }
    fn done(&self) -> bool {
        self.pos >= self.items.len()
    }
    /// `IDENT ('.' IDENT)*`
    fn dotted_path(&mut self) -> Vec<String> {
        let mut path = vec![self.expect("IDENT").text.clone()];
        while self.tok(".").is_some() {
            path.push(self.expect("IDENT").text.clone());
        }
        path
    }
    /// `'&' 'mut'?`, as the word the schema uses.
    fn borrow_mode(&mut self) -> Option<&'static str> {
        self.tok("&")?;
        Some(if self.tok("mut").is_some() { "ref_mut" } else { "ref" })
    }
}

fn word(kind: Kind, field: usize, w: &str) -> Value {
    match kind.info().fields[field].ty {
        FieldType::Word(words) => Value::Word(words.iter().position(|x| *x == w).unwrap_or_else(|| panic!("no word {w}")) as u8),
        _ => panic!("field {field} of {} is not a word field", kind.name()),
    }
}

fn field_named(kind: Kind, name: &str) -> Option<usize> {
    kind.info().fields.iter().position(|fi| fi.name == name)
}

fn text(s: &str) -> Value {
    Value::Text(s.to_string())
}

fn some(n: impl Into<Box<Node>>) -> Value {
    Value::Node(n.into())
}

struct Builder<'a> {
    tokens: &'a [Token],
    text: &'a str,
    /// The effect parameters in scope, in the order they are declared (EFF-4).
    effect_scope: Vec<String>,
    /// How many levels of the tree enclose the node being built, at least.
    level: usize,
    /// The problems of the declarations that became error nodes.
    issues: Vec<BuildIssue>,
}

impl<'a> Builder<'a> {
    fn new(tokens: &'a [Token], text: &'a str) -> Builder<'a> {
        Builder { tokens, text, effect_scope: Vec::new(), level: 0, issues: Vec::new() }
    }
    fn cur(&self, n: &'a CstNode) -> Cur<'a> {
        Cur { items: &n.children, pos: 0, tokens: self.tokens }
    }
    fn span(&self, n: &CstNode) -> Span {
        if n.end <= n.first {
            return Span::default();
        }
        Span { start: self.tokens[n.first as usize].start as u32, end: self.tokens[n.end as usize - 1].end as u32 }
    }
    fn node(&self, kind: Kind, from: &CstNode) -> Node {
        let mut n = Node::new(kind);
        n.span = self.span(from);
        n
    }
    fn boxed(&self, kind: Kind, from: &CstNode) -> Box<Node> {
        Box::new(self.node(kind, from))
    }
    /// The text of a node whose first child is a token, such as an operator.
    fn only_text(&self, n: &'a CstNode) -> &'a str {
        &self.tokens[n.first as usize].text
    }
    fn error_node(&self, span: Span) -> Node {
        let mut n = Node::new(Kind::Error);
        n.set(f::ERROR_RAW, text(&self.text[span.start as usize..span.end as usize]));
        n.span = span;
        n
    }
    fn issue(&self, at: &CstNode, rule: &'static str, message: &str) -> Box<BuildIssue> {
        let mut i = self.issue_at(at.first as usize, rule, message);
        i.end = self.span(at).end as usize;
        i
    }
    fn issue_at(&self, token: usize, rule: &'static str, message: &str) -> Box<BuildIssue> {
        let t = &self.tokens[token];
        Box::new(BuildIssue { offset: t.start, end: t.end, line: t.line, col: t.col, rule, message: message.to_string() })
    }

    /// Counts one more level of nesting. Each is at least one level of the tree, so passing the
    /// limit here means that the tree would pass it (REP-20).
    fn enter(&mut self, n: &CstNode) -> R<()> {
        self.level += 1;
        if self.level > MAX_DEPTH {
            return Err(self.too_deep(n.first as usize));
        }
        Ok(())
    }

    fn too_deep(&self, token: usize) -> Box<BuildIssue> {
        let message = format!(
            "this is nested too deep: a module's tree is at most {MAX_DEPTH} nodes deep; name parts of it with `let` or move them to functions"
        );
        self.issue_at(token, "REP-20", &message)
    }

    /// Rejects a tree that would be deeper than the limit below `above` enclosing nodes. A long
    /// chain of operators or calls is this deep without being nested in the text (REP-20).
    fn within_depth(&self, node: Node, above: usize) -> R<Node> {
        if node.depth() + above <= MAX_DEPTH {
            return Ok(node);
        }
        // Report the innermost statement around the deepest node.
        let (mut deepest, mut at) = (0, node.span.start);
        let mut stack = vec![(&node, 1usize, node.span.start)];
        while let Some((n, depth, stmt)) = stack.pop() {
            let stmt = if CAT_STMT.contains(&n.kind) { n.span.start } else { stmt };
            if depth > deepest {
                (deepest, at) = (depth, stmt);
            }
            stack.extend(n.children().map(|c| (c, depth + 1, stmt)));
        }
        Err(self.too_deep(self.tokens.partition_point(|t| t.start < at as usize)))
    }

    /// Builds a phrase of any rule that an edit can write on its own (REP-16).
    fn element(&mut self, n: &'a CstNode) -> R<Node> {
        match n.rule_name() {
            "item" => self.item(n),
            "trait_member" | "impl_member" | "extern_member" => self.member(n),
            "attribute" => self.attribute(n),
            "attr_arg" => self.attr_arg(n),
            "contract" => self.contract(n),
            "param" => self.param(n),
            "generic_param" => self.generic_param(n),
            "in_clause" => Ok(self.deps(n)),
            "effects_clause" => Ok(self.effects(n)),
            "fn_bound_sig" => self.bound_sig(n),
            "field" => self.field(n),
            "variant" => self.variant(n),
            "variant_payload" => self.payload(n),
            "type" => self.ty(n).map(|n| *n),
            "type_arg" => self.type_arg(n).map(|n| *n),
            "path_type" => self.path_type(n).map(|n| *n),
            "array_len" => self.array_len(n),
            "block" => self.block(n).map(|n| *n),
            "stmt" => self.stmt(n),
            "if_stmt" => self.if_stmt(n),
            "expr" | "init" | "orelse_rhs" => self.expr(n).map(|n| *n),
            "arg" => self.arg(n),
            "capture" => Ok(self.capture(n)),
            "pattern" => self.pattern(n).map(|n| *n),
            "sub_pattern" => self.sub_pattern(n).map(|n| *n),
            other => unreachable!("no edit writes a `{other}`"),
        }
    }

    // ---- items ----

    /// Builds the items of a module or the members of a block. One that has an error becomes an
    /// error node, and the others are kept.
    fn declarations(&mut self, list: &'a [Cst], build: impl Fn(&mut Self, &'a CstNode) -> R<Node>) -> Vec<Node> {
        let mut out = Vec::new();
        for c in list {
            match c {
                Cst::Node(n) => {
                    let (level, effects) = (self.level, self.effect_scope.len());
                    let built = build(self, n).and_then(|node| self.within_depth(node, level));
                    out.push(built.unwrap_or_else(|issue| {
                        self.issues.push(*issue);
                        self.error_node(self.span(n))
                    }));
                    self.level = level;
                    self.effect_scope.truncate(effects);
                }
                Cst::Error(first, end) => {
                    let start = self.tokens[*first as usize].start as u32;
                    let end = if end > first { self.tokens[*end as usize - 1].end as u32 } else { start };
                    out.push(self.error_node(Span { start, end }));
                }
                Cst::Tok(_) => {}
            }
        }
        out
    }

    /// The members between the braces that end a block of them.
    fn members(&mut self, c: &Cur<'a>) -> Value {
        self.level += 1;
        let members = self.declarations(&c.items[c.pos..], |b, n| b.member(n));
        self.level -= 1;
        Value::List(members)
    }

    fn item(&mut self, n: &'a CstNode) -> R<Node> {
        let mark = self.effect_scope.len();
        let mut c = self.cur(n);
        let attrs = self.attributes(&mut c)?;
        let vis = self.visibility(&mut c);
        let body = self.cur(c.expect_node("item_body")).any_node().expect("item_body has one child");
        let node = self.item_form(body)?;
        self.effect_scope.truncate(mark);
        Ok(self.declared(node, n, attrs, vis))
    }

    fn item_form(&mut self, n: &'a CstNode) -> R<Node> {
        match n.rule_name() {
            "fn_item" => self.fn_item(n, None),
            "data_item" => self.data_item(n),
            "union_item" => self.union_item(n),
            "trait_item" => self.trait_item(n, false),
            "impl_item" => self.impl_item(n, None),
            "type_item" => self.type_item(n),
            "const_item" => self.const_item(n),
            "static_item" | "extern_static" => self.static_item(n),
            "use_item" => Ok(self.use_item(n)),
            "extern_item" => self.extern_item(n),
            "unsafe_item" => self.unsafe_item(n),
            "assoc_type" => self.assoc_type(n),
            other => unreachable!("item {other}"),
        }
    }

    /// Completes a declaration built from its body with its attributes, visibility and span.
    fn declared(&self, mut node: Node, n: &CstNode, attrs: Vec<Node>, vis: Option<&str>) -> Node {
        node.span = self.span(n);
        if let Some(i) = field_named(node.kind, "attrs") {
            node.set(i, Value::List(attrs));
        }
        if let (Some(i), Some(v)) = (field_named(node.kind, "vis"), vis) {
            node.set(i, word(node.kind, i, v));
        }
        node
    }

    fn visibility(&self, c: &mut Cur<'a>) -> Option<&'a str> {
        c.node("visibility").map(|v| self.only_text(v))
    }

    fn attributes(&mut self, c: &mut Cur<'a>) -> R<Vec<Node>> {
        let mut attrs = Vec::new();
        while let Some(n) = c.node("attribute") {
            attrs.push(self.attribute(n)?);
        }
        Ok(attrs)
    }

    fn attribute(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        c.expect("@");
        let mut a = self.node(Kind::Attr, n);
        a.set(f::ATTR_NAME, text(&c.expect("IDENT").text));
        if let Some(args) = c.node("attr_args") {
            a.set(f::ATTR_ARGS, Value::List(self.attr_args(args)?));
        }
        Ok(a)
    }

    fn attr_args(&mut self, n: &'a CstNode) -> R<Vec<Node>> {
        self.enter(n)?;
        let mut c = self.cur(n);
        c.expect("(");
        let mut out = Vec::new();
        while let Some(arg) = c.node("attr_arg") {
            out.push(self.attr_arg(arg)?);
            c.tok(",");
        }
        self.level -= 1;
        Ok(out)
    }

    fn attr_arg(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        if let Some(word) = c.node("attr_word") {
            let mut w = self.node(Kind::AttrWord, n);
            w.set(f::ATTR_WORD_NAME, text(self.only_text(word)));
            if let Some(args) = c.node("attr_args") {
                w.set(f::ATTR_WORD_ARGS, Value::List(self.attr_args(args)?));
            }
            return Ok(w);
        }
        if let Some(s) = c.tok("STRING") {
            let mut w = self.node(Kind::AttrStr, n);
            w.set(f::ATTR_STR_VALUE, text(&s.text));
            return Ok(w);
        }
        let mut w = self.node(Kind::AttrInt, n);
        w.set(f::ATTR_INT_VALUE, text(&canonical_number(&c.expect("INT").text)));
        Ok(w)
    }

    fn fn_item(&mut self, n: &'a CstNode, abi: Option<&str>) -> R<Node> {
        let mut c = self.cur(n);
        let mut node = self.node(Kind::Fn, n);
        c.expect("fn");
        node.set(f::FN_NAME, text(&c.expect("IDENT").text));
        if let Some(abi) = abi {
            node.set(f::FN_ABI, text(abi));
        }
        let mut generics = self.generics(&mut c)?;
        // A parameter for a callable takes borrows by itself, so canonical form omits `ref` (TYP-30).
        for g in generics.iter_mut().filter(|g| takes_callables(g)) {
            g.set(f::GENERIC_TYPE_REF, Value::Flag(false));
        }
        node.set(f::FN_GENERICS, Value::List(generics));
        node.set(f::FN_PARAMS, Value::List(self.params(&mut c)?));
        node.set(f::FN_FAILS, self.fails(&mut c)?);
        node.set(f::FN_EFFECTS, self.effects_unless_default(&mut c));
        self.fn_ret(&mut c, &mut node, f::FN_RET, f::FN_RET_DEPS)?;
        node.set(f::FN_SAFETY, self.safety(&mut c));
        let mut contracts = Vec::new();
        while let Some(k) = c.node("contract") {
            contracts.push(self.contract(k)?);
        }
        node.set(f::FN_CONTRACTS, Value::List(contracts));
        if let Some(b) = self.cur(c.expect_node("fn_body")).node("block") {
            node.set(f::FN_BODY, some(self.block(b)?));
        }
        Ok(node)
    }

    fn contract(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let clause = &c.any_tok().unwrap().text;
        let mut k = self.node(Kind::Contract, n);
        k.set(f::CONTRACT_CLAUSE, word(Kind::Contract, f::CONTRACT_CLAUSE, clause));
        k.set(f::CONTRACT_EXPR, some(self.expr(c.expect_node("expr"))?));
        Ok(k)
    }

    fn safety(&self, c: &mut Cur<'a>) -> Value {
        let Some(s) = c.node("safety_clause") else { return Value::Absent };
        let mut sc = self.cur(s);
        sc.expect("safety");
        text(&sc.expect("STRING").text)
    }

    /// `'(' param (',' param)* ','? ')'`
    fn params(&mut self, c: &mut Cur<'a>) -> R<Vec<Node>> {
        c.expect("(");
        let mut params = Vec::new();
        while let Some(p) = c.node("param") {
            params.push(self.param(p)?);
            c.tok(",");
        }
        c.expect(")");
        Ok(params)
    }

    fn param(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        if let Some(sp) = c.node("self_param") {
            let mode = self.cur(sp).borrow_mode().unwrap_or("value");
            let mut p = self.node(Kind::ParamSelf, n);
            p.set(f::PARAM_SELF_MODE, word(Kind::ParamSelf, f::PARAM_SELF_MODE, mode));
            p.set(f::PARAM_SELF_DEPS, self.deps_clause(&mut c));
            return Ok(p);
        }
        if c.tok("...").is_some() {
            return Ok(self.node(Kind::ParamMore, n));
        }
        let mut p = self.node(Kind::Param, n);
        p.set(f::PARAM_NAME, text(&c.expect("IDENT").text));
        c.expect(":");
        p.set(f::PARAM_TYPE, some(self.ty(c.expect_node("type"))?));
        p.set(f::PARAM_DEPS, self.deps_clause(&mut c));
        Ok(p)
    }

    fn deps_clause(&self, c: &mut Cur<'a>) -> Value {
        c.node("in_clause").map_or(Value::Absent, |n| some(self.deps(n)))
    }

    fn deps(&self, n: &'a CstNode) -> Node {
        let mut c = self.cur(n);
        c.expect("in");
        c.tok("[");
        let (mut names, mut through) = (Vec::new(), Vec::new());
        while let Some(d) = c.node("dependency") {
            let mut d = self.cur(d);
            let list = if d.tok("*").is_some() { &mut through } else { &mut names };
            list.push(d.any_tok().expect("a name").text.clone());
            c.tok(",");
        }
        let mut d = self.node(Kind::Deps, n);
        d.set(f::DEPS_NAMES, Value::Texts(names));
        d.set(f::DEPS_THROUGH, Value::Texts(through));
        d
    }

    /// An `effects` clause, in canonical order (EFF-4).
    fn effects(&self, n: &'a CstNode) -> Node {
        let mut c = self.cur(n);
        c.expect("effects");
        c.expect("[");
        let mut names = Vec::new();
        while let Some(t) = c.tok("IDENT").or_else(|| c.tok("Self")) {
            names.push(t.text.clone());
            c.tok(",");
        }
        // The effects of the language come first, then `Self` and the parameters as declared.
        let scope = &self.effect_scope;
        names.sort_by_key(|name| match EFFECTS.iter().position(|e| e == name) {
            Some(i) => (0, i),
            None if name == "Self" => (1, 0),
            None => scope.iter().position(|e| e == name).map_or((3, 0), |i| (2, i)),
        });
        let mut e = self.node(Kind::Effects, n);
        e.set(f::EFFECTS_NAMES, Value::Texts(names));
        e
    }

    /// An `effects` clause, unless it is the default, `effects [trap]`, which canonical form omits.
    fn effects_unless_default(&self, c: &mut Cur<'a>) -> Value {
        let Some(n) = c.node("effects_clause") else { return Value::Absent };
        let e = self.effects(n);
        match e.texts(f::EFFECTS_NAMES) {
            [only] if only == "trap" => Value::Absent,
            _ => some(e),
        }
    }

    fn fails(&mut self, c: &mut Cur<'a>) -> R<Value> {
        let Some(n) = c.node("fails_clause") else { return Ok(Value::Absent) };
        let mut fc = self.cur(n);
        fc.expect("fails");
        Ok(some(self.path_type(fc.expect_node("path_type"))?))
    }

    /// `'->' type in_clause?`, into the fields `ret` and `deps`.
    fn fn_ret(&mut self, c: &mut Cur<'a>, node: &mut Node, ret: usize, deps: usize) -> R<()> {
        if let Some(n) = c.node("fn_ret") {
            let mut rc = self.cur(n);
            rc.expect("->");
            node.set(ret, some(self.ty(rc.expect_node("type"))?));
            node.set(deps, self.deps_clause(&mut rc));
        }
        Ok(())
    }

    fn generics(&mut self, c: &mut Cur<'a>) -> R<Vec<Node>> {
        let Some(n) = c.node("generics") else { return Ok(Vec::new()) };
        // Effect parameters are in scope in the whole item, including earlier bounds.
        for child in &n.children {
            if let Cst::Node(g) = child {
                let mut gc = self.cur(g);
                if gc.tok("effect").is_some() {
                    self.effect_scope.push(gc.expect("IDENT").text.clone());
                } else {
                    // What the methods of a type parameter do has its name (EFF-21).
                    while gc.node("param_modifier").is_some() {}
                    self.effect_scope.extend(gc.tok("IDENT").map(|t| t.text.clone()));
                }
            }
        }
        let mut gc = self.cur(n);
        gc.expect("[");
        let mut out = Vec::new();
        while let Some(g) = gc.node("generic_param") {
            out.push(self.generic_param(g)?);
            gc.tok(",");
        }
        Ok(out)
    }

    /// `ref` and `linear`, each at most once (TYP-30, TYP-33).
    fn modifiers(&self, c: &mut Cur<'a>, k: &mut Node, reference: usize, linear: usize) -> R<()> {
        while let Some(m) = c.node("param_modifier") {
            let modifier = self.only_text(m);
            let field = if modifier == "ref" { reference } else { linear };
            if k.flag(field) {
                return Err(self.issue(m, "TYP-30", &format!("`{modifier}` is written twice")));
            }
            k.set(field, Value::Flag(true));
        }
        Ok(())
    }

    fn generic_param(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        if c.tok("const").is_some() {
            let mut k = self.node(Kind::GenericConst, n);
            k.set(f::GENERIC_CONST_NAME, text(&c.expect("IDENT").text));
            c.expect(":");
            k.set(f::GENERIC_CONST_TYPE, some(self.ty(c.expect_node("type"))?));
            return Ok(k);
        }
        if c.tok("effect").is_some() {
            let mut k = self.node(Kind::GenericEffect, n);
            k.set(f::GENERIC_EFFECT_NAME, text(&c.expect("IDENT").text));
            return Ok(k);
        }
        let mut k = self.node(Kind::GenericType, n);
        self.modifiers(&mut c, &mut k, f::GENERIC_TYPE_REF, f::GENERIC_TYPE_LINEAR)?;
        let name = text(&c.tok("Self").unwrap_or_else(|| c.expect("IDENT")).text);
        if c.tok(".").is_some() {
            if k.flag(f::GENERIC_TYPE_REF) || k.flag(f::GENERIC_TYPE_LINEAR) {
                return Err(self.issue(n, "TYP-53", "`ref` and `linear` belong to a parameter, and this names a type of one"));
            }
            let mut k = self.node(Kind::GenericItem, n);
            k.set(f::GENERIC_ITEM_BASE, name);
            k.set(f::GENERIC_ITEM_NAME, text(&c.expect("IDENT").text));
            if c.tok(":").is_some() {
                k.set(f::GENERIC_ITEM_BOUNDS, Value::List(self.bounds(&mut c)?));
            }
            if c.tok("=").is_some() {
                k.set(f::GENERIC_ITEM_VALUE, some(self.ty(c.expect_node("type"))?));
            }
            if k.list(f::GENERIC_ITEM_BOUNDS).is_empty() == k.node(f::GENERIC_ITEM_VALUE).is_none() {
                return Err(self.issue(n, "TYP-53", "this says either what the type implements, as in `I.Item: Ord`, or which type it is, as in `I.Item = u32`"));
            }
            return Ok(k);
        }
        k.set(f::GENERIC_TYPE_NAME, name);
        if c.tok(":").is_some() {
            k.set(f::GENERIC_TYPE_BOUNDS, Value::List(self.bounds(&mut c)?));
        }
        if c.tok("=").is_some() {
            k.set(f::GENERIC_TYPE_DEFAULT, some(self.ty(c.expect_node("type"))?));
        }
        Ok(k)
    }

    /// `bound ('+' bound)*`, flattened into the parent.
    fn bounds(&mut self, c: &mut Cur<'a>) -> R<Vec<Node>> {
        let mut out = Vec::new();
        while let Some(b) = c.node("bound") {
            out.push(self.bound(b)?);
            if c.tok("+").is_none() {
                break;
            }
        }
        Ok(out)
    }

    fn bound(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let mut b = self.node(Kind::Bound, n);
        b.set(f::BOUND_PATH, some(self.path_type(c.expect_node("path_type"))?));
        if let Some(sig) = c.node("fn_bound_sig") {
            b.set(f::BOUND_SIG, some(self.bound_sig(sig)?));
        }
        Ok(b)
    }

    fn bound_sig(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let mut s = self.node(Kind::BoundSig, n);
        c.expect("(");
        s.set(f::BOUND_SIG_PARAMS, Value::List(self.types_until_close(&mut c)?));
        s.set(f::BOUND_SIG_FAILS, self.fails(&mut c)?);
        s.set(f::BOUND_SIG_EFFECTS, self.effects_unless_default(&mut c));
        if c.tok("->").is_some() {
            s.set(f::BOUND_SIG_RET, some(self.path_type(c.expect_node("path_type"))?));
        }
        Ok(s)
    }

    /// `type (',' type)* ','? ')'` after an opening parenthesis.
    fn types_until_close(&mut self, c: &mut Cur<'a>) -> R<Vec<Node>> {
        let mut out = Vec::new();
        while let Some(t) = c.node("type") {
            out.push(*self.ty(t)?);
            c.tok(",");
        }
        c.expect(")");
        Ok(out)
    }

    fn data_item(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        // `ref linear` is the only one of two words.
        let modifier = c.node("data_modifier").map(|m| if m.end > m.first + 1 { "ref_linear" } else { self.only_text(m) });
        let def = c.any_node().expect("struct_def or enum_def");
        let mut node = if def.rule_name() == "struct_def" { self.struct_def(def)? } else { self.enum_def(def)? };
        if let Some(m) = modifier {
            let field = field_named(node.kind, "modifier").unwrap();
            node.set(field, word(node.kind, field, m));
        }
        Ok(node)
    }

    fn struct_def(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let mut k = self.node(Kind::Struct, n);
        c.expect("struct");
        k.set(f::STRUCT_NAME, text(&c.expect("IDENT").text));
        k.set(f::STRUCT_GENERICS, Value::List(self.generics(&mut c)?));
        k.set(f::STRUCT_FIELDS, Value::List(self.fields(&mut c)?));
        Ok(k)
    }

    fn enum_def(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let mut k = self.node(Kind::Enum, n);
        c.expect("enum");
        k.set(f::ENUM_NAME, text(&c.expect("IDENT").text));
        k.set(f::ENUM_GENERICS, Value::List(self.generics(&mut c)?));
        c.expect("{");
        let mut variants = Vec::new();
        while let Some(v) = c.node("variant") {
            variants.push(self.variant(v)?);
            c.tok(",");
        }
        k.set(f::ENUM_VARIANTS, Value::List(variants));
        Ok(k)
    }

    fn union_item(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let mut k = self.node(Kind::Union, n);
        c.expect("union");
        k.set(f::UNION_NAME, text(&c.expect("IDENT").text));
        k.set(f::UNION_GENERICS, Value::List(self.generics(&mut c)?));
        k.set(f::UNION_FIELDS, Value::List(self.fields(&mut c)?));
        Ok(k)
    }

    /// `'{' field (',' field)* ','? '}'`
    fn fields(&mut self, c: &mut Cur<'a>) -> R<Vec<Node>> {
        c.expect("{");
        let mut out = Vec::new();
        while let Some(n) = c.node("field") {
            out.push(self.field(n)?);
            c.tok(",");
        }
        c.expect("}");
        Ok(out)
    }

    fn field(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let attrs = self.attributes(&mut c)?;
        let vis = self.visibility(&mut c);
        let mut k = self.node(Kind::Field, n);
        k.set(f::FIELD_NAME, text(self.only_text(c.expect_node("field_name"))));
        c.expect(":");
        k.set(f::FIELD_TYPE, some(self.ty(c.expect_node("type"))?));
        Ok(self.declared(k, n, attrs, vis))
    }

    fn variant(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let attrs = self.attributes(&mut c)?;
        let mut v = self.node(Kind::Variant, n);
        v.set(f::VARIANT_ATTRS, Value::List(attrs));
        v.set(f::VARIANT_NAME, text(&c.expect("IDENT").text));
        if let Some(p) = c.node("variant_payload") {
            v.set(f::VARIANT_PAYLOAD, some(self.payload(p)?));
        }
        Ok(v)
    }

    fn payload(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        c.expect("(");
        let mut items = Vec::new();
        while let Some(it) = c.node("payload_item") {
            items.push(it);
            c.tok(",");
        }
        // A named field is `type ':' type`, whose first type is only a name.
        let named = items.iter().filter(|it| it.children.len() == 3).count();
        if named == 0 {
            let mut types = Vec::new();
            for it in items {
                types.push(*self.ty(self.cur(it).expect_node("type"))?);
            }
            let mut k = self.node(Kind::PayloadPositional, n);
            k.set(f::PAYLOAD_POSITIONAL_TYPES, Value::List(types));
            return Ok(k);
        }
        if named < items.len() {
            return Err(self.issue(n, "SYN-7", "a variant's payload fields are all named or all positional"));
        }
        let mut fields = Vec::new();
        for it in items {
            let mut ic = self.cur(it);
            let first = ic.expect_node("type");
            let Some(name) = self.bare_type_name(first) else {
                return Err(self.issue(first, "SYN-7", "a payload field's name must be a bare identifier"));
            };
            ic.expect(":");
            let mut pf = self.node(Kind::PayloadField, it);
            pf.set(f::PAYLOAD_FIELD_NAME, text(name));
            pf.set(f::PAYLOAD_FIELD_TYPE, some(self.ty(ic.expect_node("type"))?));
            fields.push(pf);
        }
        let mut k = self.node(Kind::PayloadNamed, n);
        k.set(f::PAYLOAD_NAMED_FIELDS, Value::List(fields));
        Ok(k)
    }

    /// The identifier, if a `type` node is a single path segment without arguments.
    fn bare_type_name(&self, n: &'a CstNode) -> Option<&'a str> {
        let one_token = n.end == n.first + 1;
        let t = &self.tokens[n.first as usize];
        (one_token && t.kind_name() == "IDENT").then_some(t.text.as_str())
    }

    fn trait_item(&mut self, n: &'a CstNode, is_unsafe: bool) -> R<Node> {
        let mut c = self.cur(n);
        let mut k = self.node(Kind::Trait, n);
        k.set(f::TRAIT_UNSAFE, Value::Flag(is_unsafe));
        c.expect("trait");
        k.set(f::TRAIT_NAME, text(&c.expect("IDENT").text));
        k.set(f::TRAIT_GENERICS, Value::List(self.generics(&mut c)?));
        if c.tok(":").is_some() {
            k.set(f::TRAIT_SUPERTRAITS, Value::List(self.bounds(&mut c)?));
        }
        k.set(f::TRAIT_SAFETY, self.safety(&mut c));
        c.expect("{");
        k.set(f::TRAIT_MEMBERS, self.members(&c));
        Ok(k)
    }

    /// A member of a trait, an impl or an `extern` block.
    fn member(&mut self, n: &'a CstNode) -> R<Node> {
        let mark = self.effect_scope.len();
        let mut c = self.cur(n);
        let attrs = self.attributes(&mut c)?;
        let vis = self.visibility(&mut c);
        let is_unsafe = c.tok("unsafe").is_some();
        let mut node = self.item_form(c.any_node().expect("a declaration"))?;
        if is_unsafe {
            node.set(f::FN_UNSAFE, Value::Flag(true));
        }
        self.effect_scope.truncate(mark);
        Ok(self.declared(node, n, attrs, vis))
    }

    fn assoc_type(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let mut k = self.node(Kind::AssocType, n);
        c.expect("type");
        self.modifiers(&mut c, &mut k, f::ASSOC_TYPE_REF, f::ASSOC_TYPE_LINEAR)?;
        k.set(f::ASSOC_TYPE_NAME, text(&c.expect("IDENT").text));
        if c.tok(":").is_some() {
            k.set(f::ASSOC_TYPE_BOUNDS, Value::List(self.bounds(&mut c)?));
        }
        Ok(k)
    }

    fn impl_item(&mut self, n: &'a CstNode, unsafe_reason: Option<&str>) -> R<Node> {
        let mut c = self.cur(n);
        let mut k = self.node(Kind::Impl, n);
        if let Some(r) = unsafe_reason {
            k.set(f::IMPL_UNSAFE_REASON, text(r));
        }
        c.expect("impl");
        k.set(f::IMPL_GENERICS, Value::List(self.generics(&mut c)?));
        let first = self.path_type(c.expect_node("path_type"))?;
        if c.tok("for").is_some() {
            k.set(f::IMPL_TRAIT, some(first));
            k.set(f::IMPL_TARGET, some(self.ty(c.expect_node("type"))?));
        } else {
            k.set(f::IMPL_TARGET, some(first));
        }
        c.expect("{");
        k.set(f::IMPL_MEMBERS, self.members(&c));
        Ok(k)
    }

    fn type_item(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let mut k = self.node(Kind::TypeAlias, n);
        c.expect("type");
        k.set(f::TYPE_ALIAS_NAME, text(&c.expect("IDENT").text));
        k.set(f::TYPE_ALIAS_GENERICS, Value::List(self.generics(&mut c)?));
        c.expect("=");
        k.set(f::TYPE_ALIAS_VALUE, some(self.ty(c.expect_node("type"))?));
        Ok(k)
    }

    fn const_item(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let mut k = self.node(Kind::Const, n);
        c.expect("const");
        k.set(f::CONST_NAME, text(&c.expect("IDENT").text));
        c.expect(":");
        k.set(f::CONST_TYPE, some(self.ty(c.expect_node("type"))?));
        if c.tok("=").is_some() {
            k.set(f::CONST_VALUE, some(self.expr(c.expect_node("expr"))?));
        }
        Ok(k)
    }

    fn static_item(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let mut k = self.node(Kind::Static, n);
        c.expect("static");
        k.set(f::STATIC_MUTABLE, Value::Flag(c.tok("var").is_some()));
        k.set(f::STATIC_NAME, text(&c.expect("IDENT").text));
        c.expect(":");
        k.set(f::STATIC_TYPE, some(self.ty(c.expect_node("type"))?));
        if c.tok("=").is_some() {
            k.set(f::STATIC_VALUE, some(self.expr(c.expect_node("expr"))?));
        }
        Ok(k)
    }

    fn use_item(&self, n: &'a CstNode) -> Node {
        let mut c = self.cur(n);
        let mut k = self.node(Kind::Use, n);
        c.expect("use");
        k.set(f::USE_PATH, Value::Texts(c.dotted_path()));
        if c.tok("as").is_some() {
            k.set(f::USE_ALIAS, text(&c.expect("IDENT").text));
        }
        k
    }

    fn extern_item(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        c.expect("extern");
        let abi = &c.expect("STRING").text;
        if let Some(fi) = c.node("fn_item") {
            return self.fn_item(fi, Some(abi));
        }
        let mut k = self.node(Kind::ExternBlock, n);
        k.set(f::EXTERN_BLOCK_ABI, text(abi));
        c.expect("{");
        k.set(f::EXTERN_BLOCK_MEMBERS, self.members(&c));
        Ok(k)
    }

    fn unsafe_item(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        c.expect("unsafe");
        let abi = c.tok("extern").map(|_| c.expect("STRING").text.as_str());
        if let Some(fi) = c.node("fn_item") {
            let mut node = self.fn_item(fi, abi)?;
            node.set(f::FN_UNSAFE, Value::Flag(true));
            return Ok(node);
        }
        if let Some(t) = c.node("trait_item") {
            return self.trait_item(t, true);
        }
        c.expect("(");
        let reason = &c.expect("STRING").text;
        c.expect(")");
        self.impl_item(c.expect_node("impl_item"), Some(reason))
    }

    // ---- types ----

    fn ty(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        self.enter(n)?;
        let node = self.type_form(n)?;
        self.level -= 1;
        Ok(node)
    }

    fn type_form(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        let Some(t) = c.any_tok() else {
            let inner = c.any_node().expect("type form");
            return match inner.rule_name() {
                "path_type" => self.path_type(inner),
                "fn_type" => self.fn_type(inner),
                "extern_fn_type" => self.extern_fn_type(inner),
                "tuple_type" => self.tuple_type(inner),
                "array_type" => self.array_type(inner),
                other => unreachable!("type {other}"),
            };
        };
        match t.text.as_str() {
            "static" => self.type_static(n, &mut c),
            "&" => self.type_ref(n, &mut c),
            "dyn" => self.type_dyn(n, &mut c),
            other => unreachable!("type {other}"),
        }
    }

    fn type_static(&mut self, n: &'a CstNode, c: &mut Cur<'a>) -> R<Box<Node>> {
        let mut k = self.boxed(Kind::TypeStatic, n);
        k.set(f::TYPE_STATIC_INNER, some(self.ty(c.expect_node("type"))?));
        Ok(k)
    }

    fn type_ref(&mut self, n: &'a CstNode, c: &mut Cur<'a>) -> R<Box<Node>> {
        let mut k = self.boxed(Kind::TypeRef, n);
        k.set(f::TYPE_REF_MUT, Value::Flag(c.tok("mut").is_some()));
        k.set(f::TYPE_REF_INNER, some(self.ty(c.expect_node("type"))?));
        Ok(k)
    }

    fn type_dyn(&mut self, n: &'a CstNode, c: &mut Cur<'a>) -> R<Box<Node>> {
        let mut k = self.boxed(Kind::TypeDyn, n);
        k.set(f::TYPE_DYN_BOUNDS, Value::List(self.bounds(c)?));
        Ok(k)
    }

    fn fn_type(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        let mut k = self.boxed(Kind::TypeFn, n);
        c.expect("fn");
        c.expect("(");
        k.set(f::TYPE_FN_PARAMS, Value::List(self.types_until_close(&mut c)?));
        k.set(f::TYPE_FN_FAILS, self.fails(&mut c)?);
        k.set(f::TYPE_FN_EFFECTS, self.effects_unless_default(&mut c));
        if c.tok("->").is_some() {
            k.set(f::TYPE_FN_RET, some(self.ty(c.expect_node("type"))?));
        }
        Ok(k)
    }

    fn extern_fn_type(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        let mut k = self.boxed(Kind::TypeExternFn, n);
        c.expect("extern");
        k.set(f::TYPE_EXTERN_FN_ABI, text(&c.expect("STRING").text));
        c.expect("fn");
        c.expect("(");
        k.set(f::TYPE_EXTERN_FN_PARAMS, Value::List(self.types_until_close(&mut c)?));
        k.set(f::TYPE_EXTERN_FN_EFFECTS, self.effects_unless_default(&mut c));
        if c.tok("->").is_some() {
            k.set(f::TYPE_EXTERN_FN_RET, some(self.ty(c.expect_node("type"))?));
        }
        Ok(k)
    }

    fn tuple_type(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        let mut k = self.boxed(Kind::TypeTuple, n);
        c.expect("(");
        k.set(f::TYPE_TUPLE_ELEMS, Value::List(self.types_until_close(&mut c)?));
        Ok(k)
    }

    fn array_type(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        let mut k = self.boxed(Kind::TypeArray, n);
        c.expect("[");
        k.set(f::TYPE_ARRAY_ELEM, some(self.ty(c.expect_node("type"))?));
        c.expect(";");
        k.set(f::TYPE_ARRAY_LEN, some(self.array_len(c.expect_node("array_len"))?));
        Ok(k)
    }

    fn array_len(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        if let Some(i) = c.tok("INT") {
            let mut x = self.node(Kind::LenInt, n);
            x.set(f::LEN_INT_VALUE, text(&canonical_number(&i.text)));
            return Ok(x);
        }
        if c.tok("{").is_some() {
            let mut x = self.node(Kind::LenExpr, n);
            x.set(f::LEN_EXPR_EXPR, some(self.expr(c.expect_node("expr"))?));
            return Ok(x);
        }
        let mut x = self.node(Kind::LenPath, n);
        x.set(f::LEN_PATH_PATH, Value::Texts(c.dotted_path()));
        Ok(x)
    }

    fn path_type(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        let mut segments = Vec::new();
        while let Some(s) = c.node("type_segment") {
            segments.push(self.segment(s)?);
            c.tok(".");
        }
        if let [s] = &segments[..]
            && s.text(f::SEGMENT_NAME) == Some("never") && s.list(f::SEGMENT_ARGS).is_empty() {
                return Ok(self.boxed(Kind::TypeNever, n));
            }
        let mut k = self.boxed(Kind::TypePath, n);
        k.set(f::TYPE_PATH_SEGMENTS, Value::List(segments));
        Ok(k)
    }

    fn segment(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let mut seg = self.node(Kind::Segment, n);
        seg.set(f::SEGMENT_NAME, text(&c.any_tok().unwrap().text));
        if let Some(args) = c.node("type_args") {
            let mut ac = self.cur(args);
            ac.expect("[");
            let mut list = Vec::new();
            while let Some(a) = ac.node("type_arg") {
                list.push(*self.type_arg(a)?);
                ac.tok(",");
            }
            seg.set(f::SEGMENT_ARGS, Value::List(list));
        }
        Ok(seg)
    }

    fn type_arg(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        if let Some(t) = c.node("type") {
            return self.ty(t);
        }
        if let Some(i) = c.tok("INT") {
            let mut x = self.boxed(Kind::TypeArgInt, n);
            x.set(f::TYPE_ARG_INT_VALUE, text(&canonical_number(&i.text)));
            return Ok(x);
        }
        c.expect("{");
        let mut x = self.boxed(Kind::TypeArgExpr, n);
        x.set(f::TYPE_ARG_EXPR_EXPR, some(self.expr(c.expect_node("expr"))?));
        Ok(x)
    }

    // ---- statements ----

    fn block(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        self.enter(n)?;
        let mut c = self.cur(n);
        c.expect("{");
        let mut stmts = Vec::new();
        while let Some(s) = c.node("stmt") {
            stmts.push(self.stmt(s)?);
        }
        let mut k = Box::new(self.node(Kind::Block, n));
        k.set(f::BLOCK_STMTS, Value::List(stmts));
        self.level -= 1;
        Ok(k)
    }

    fn stmt(&mut self, n: &'a CstNode) -> R<Node> {
        let form = match n.children.as_slice() {
            [Cst::Node(only)] if n.rule_name() == "stmt" => only,
            _ => n,
        };
        let mut node = self.stmt_form(form)?;
        node.span = self.span(n);
        Ok(node)
    }

    fn stmt_form(&mut self, n: &'a CstNode) -> R<Node> {
        match n.rule_name() {
            "let_stmt" => self.let_stmt(n),
            "var_stmt" => self.var_stmt(n),
            "if_stmt" => self.if_stmt(n),
            "match_stmt" => self.match_construct(self.cur(n).expect_node("match_construct"), false),
            "for_stmt" => self.for_stmt(n),
            "while_stmt" => self.while_stmt(n),
            "loop_stmt" => self.loop_stmt(n),
            "label_stmt" => self.label_stmt(n),
            "return_stmt" => self.return_stmt(n),
            "fail_stmt" => self.fail_stmt(n),
            "break_stmt" => Ok(self.jump_stmt(n, Kind::Break, f::BREAK_LABEL)),
            "continue_stmt" => Ok(self.jump_stmt(n, Kind::Continue, f::CONTINUE_LABEL)),
            "defer_stmt" => self.defer_stmt(n),
            "unsafe_block" => self.unsafe_block(n),
            "block" => Ok(*self.block(n)?),
            "asm_stmt" => self.asm_stmt(n),
            "expr_stmt" => self.expr_stmt(n),
            other => unreachable!("statement {other}"),
        }
    }

    fn let_stmt(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let mut k = self.node(Kind::Let, n);
        c.expect("let");
        k.set(f::LET_PATTERN, some(self.pattern(c.expect_node("pattern"))?));
        if c.tok(":").is_some() {
            k.set(f::LET_TYPE, some(self.ty(c.expect_node("type"))?));
        }
        c.expect("=");
        k.set(f::LET_INIT, some(self.expr(c.expect_node("init"))?));
        Ok(k)
    }

    fn var_stmt(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let mut k = self.node(Kind::Var, n);
        c.expect("var");
        k.set(f::VAR_NAME, text(&c.expect("IDENT").text));
        if c.tok(":").is_some() {
            k.set(f::VAR_TYPE, some(self.ty(c.expect_node("type"))?));
        }
        if c.tok("=").is_some() {
            k.set(f::VAR_INIT, some(self.expr(c.expect_node("init"))?));
        }
        Ok(k)
    }

    fn if_stmt(&mut self, n: &'a CstNode) -> R<Node> {
        self.enter(n)?;
        let mut c = self.cur(n);
        let mut k = self.node(Kind::If, n);
        c.expect("if");
        k.set(f::IF_COND, some(self.expr(c.expect_node("expr"))?));
        k.set(f::IF_THEN, some(self.block(c.expect_node("block"))?));
        if let Some(e) = c.node("else_part") {
            k.set(f::IF_ELSE, some(self.else_part(e)?));
        }
        self.level -= 1;
        Ok(k)
    }

    fn else_part(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        c.expect("else");
        match c.node("if_stmt") {
            Some(i) => Ok(Box::new(self.if_stmt(i)?)),
            None => self.block(c.expect_node("block")),
        }
    }

    fn match_construct(&mut self, n: &'a CstNode, gives: bool) -> R<Node> {
        let mut c = self.cur(n);
        let mut k = self.node(Kind::Match, n);
        c.expect("match");
        k.set(f::MATCH_SCRUTINEE, some(self.expr(c.expect_node("expr"))?));
        c.expect("{");
        let arms = self.arms(&mut c, gives)?;
        k.set(f::MATCH_ARMS, Value::List(arms));
        Ok(k)
    }

    /// The arms of a `match`: heads and bodies follow each other in one flat list. In one that gives a value, so does a `match`
    /// that is an arm. Elsewhere it is short for a block with this statement.
    fn arms(&mut self, c: &mut Cur<'a>, gives: bool) -> R<Vec<Node>> {
        let mut arms = Vec::new();
        while let Some(head) = c.node("arm_head") {
            let mut arm = self.node(Kind::Arm, head);
            let mut hc = self.cur(head);
            arm.set(f::ARM_PATTERN, some(self.pattern(hc.expect_node("pattern"))?));
            if hc.tok("if").is_some() {
                arm.set(f::ARM_GUARD, some(self.expr(hc.expect_node("expr"))?));
            }
            let body = c.any_node().expect("the body of an arm");
            arm.span.end = self.span(body).end;
            let what = if body.rule_name() == "block" {
                self.block(body)?
            } else if body.rule_name() == "match_construct" {
                let inner = self.match_construct(body, gives)?;
                if gives { Box::new(inner) } else { self.block_of(inner, body) }
            } else {
                let mut short = self.cur(body);
                match short.node("arm_jump") {
                    Some(j) => self.arm_jump(j)?,
                    None => self.arm_expr(short.expect_node("arm_expr"))?,
                }
            };
            arm.set(f::ARM_BODY, some(what));
            if let Some(comma) = c.tok(",") {
                arm.span.end = comma.end as u32;
            }
            arms.push(arm);
        }
        Ok(arms)
    }

    /// `=> return x,` is short for a block with this statement.
    fn arm_jump(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let jump = match self.tokens[n.first as usize].text.as_str() {
            "return" => self.return_stmt(n)?,
            "fail" => self.fail_stmt(n)?,
            "break" => self.jump_stmt(n, Kind::Break, f::BREAK_LABEL),
            _ => self.jump_stmt(n, Kind::Continue, f::CONTINUE_LABEL),
        };
        Ok(self.block_of(jump, n))
    }

    /// `=> x = y,` is short for a block with this assignment.
    fn arm_expr(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        c.expect_node("expr");
        if !c.done() {
            let set = self.expr_stmt(n)?;
            return Ok(self.block_of(set, n));
        }
        self.expr(self.cur(n).expect_node("expr"))
    }

    fn block_of(&self, statement: Node, n: &'a CstNode) -> Box<Node> {
        let mut block = self.boxed(Kind::Block, n);
        block.set(f::BLOCK_STMTS, Value::List(vec![statement]));
        block
    }

    fn label_stmt(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        c.expect("label");
        let label = text(&c.expect("IDENT").text);
        let mut node = self.stmt_form(c.any_node().expect("labelled loop"))?;
        let field = field_named(node.kind, "label").expect("loops have labels");
        node.set(field, label);
        Ok(node)
    }

    fn for_stmt(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let mut k = self.node(Kind::For, n);
        c.expect("for");
        k.set(f::FOR_PATTERN, some(self.pattern(c.expect_node("pattern"))?));
        c.expect("in");
        k.set(f::FOR_ITER, some(self.expr(c.expect_node("expr"))?));
        k.set(f::FOR_BODY, some(self.block(c.expect_node("block"))?));
        Ok(k)
    }

    fn while_stmt(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let mut k = self.node(Kind::While, n);
        c.expect("while");
        k.set(f::WHILE_COND, some(self.expr(c.expect_node("expr"))?));
        k.set(f::WHILE_BODY, some(self.block(c.expect_node("block"))?));
        Ok(k)
    }

    fn loop_stmt(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let mut k = self.node(Kind::Loop, n);
        c.expect("loop");
        k.set(f::LOOP_BODY, some(self.block(c.expect_node("block"))?));
        Ok(k)
    }

    fn return_stmt(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let mut k = self.node(Kind::Return, n);
        c.expect("return");
        if let Some(i) = c.node("init") {
            k.set(f::RETURN_VALUE, some(self.expr(i)?));
        }
        Ok(k)
    }

    fn fail_stmt(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let mut k = self.node(Kind::Fail, n);
        c.expect("fail");
        k.set(f::FAIL_VALUE, some(self.expr(c.expect_node("expr"))?));
        Ok(k)
    }

    /// `break`, `continue`, with or without a label, as a statement or a control transfer.
    fn jump_stmt(&mut self, n: &'a CstNode, kind: Kind, label: usize) -> Node {
        let mut c = self.cur(n);
        let mut k = self.node(kind, n);
        c.any_tok();
        if let Some(l) = c.tok("IDENT") {
            k.set(label, text(&l.text));
        }
        k
    }

    fn defer_stmt(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let mut k = self.node(Kind::Defer, n);
        c.expect("defer");
        k.set(f::DEFER_BODY, some(self.block(c.expect_node("block"))?));
        Ok(k)
    }

    fn unsafe_block(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let mut k = self.node(Kind::UnsafeBlock, n);
        c.expect("unsafe");
        c.expect("(");
        k.set(f::UNSAFE_BLOCK_REASON, text(&c.expect("STRING").text));
        c.expect(")");
        k.set(f::UNSAFE_BLOCK_BODY, some(self.block(c.expect_node("block"))?));
        Ok(k)
    }

    fn asm_stmt(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let mut k = self.node(Kind::Asm, n);
        c.expect("asm");
        c.expect("(");
        let mut lines = vec![c.expect("STRING").text.to_string()];
        let mut operands = Vec::new();
        while c.tok(",").is_some() {
            if let Some(line) = c.tok("STRING") {
                lines.push(line.text.to_string());
            } else if let Some(op) = c.node("asm_operand") {
                operands.push(self.asm_operand(op)?);
            }
        }
        k.set(f::ASM_LINES, Value::Texts(lines));
        k.set(f::ASM_OPERANDS, Value::List(operands));
        Ok(k)
    }

    fn asm_operand(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let mut o = self.node(Kind::AsmOperand, n);
        o.set(f::ASM_OPERAND_CLASS, text(self.only_text(c.expect_node("asm_kind"))));
        c.expect("(");
        let mut words = Vec::new();
        while let Some(w) = c.node("asm_word") {
            words.push(self.only_text(w).to_string());
            c.tok(",");
        }
        c.expect(")");
        o.set(f::ASM_OPERAND_WORDS, Value::Texts(words));
        if let Some(e) = c.node("expr") {
            o.set(f::ASM_OPERAND_VALUE, some(self.expr(e)?));
        }
        Ok(o)
    }

    fn expr_stmt(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let e = self.expr(c.expect_node("expr"))?;
        let Some(tail) = c.node("assign_tail") else {
            let mut k = self.node(Kind::ExprStmt, n);
            k.set(f::EXPR_STMT_EXPR, some(e));
            return Ok(k);
        };
        let mut tc = self.cur(tail);
        let (op, value) = match tc.node("compound_op") {
            Some(op) => (self.only_text(op), tc.expect_node("expr")),
            None => {
                tc.expect("=");
                ("=", tc.expect_node("init"))
            }
        };
        let op = match op {
            "=" => "set",
            "+=" => "add",
            "-=" => "sub",
            "*=" => "mul",
            "/=" => "div",
            "%=" => "rem",
            "&=" => "and",
            "|=" => "or",
            "^=" => "xor",
            "<<=" => "shl",
            ">>=" => "shr",
            other => unreachable!("compound operator {other}"),
        };
        let mut k = self.node(Kind::Assign, n);
        k.set(f::ASSIGN_OP, word(Kind::Assign, f::ASSIGN_OP, op));
        k.set(f::ASSIGN_PLACE, some(e));
        k.set(f::ASSIGN_VALUE, some(self.expr(value)?));
        Ok(k)
    }

    // ---- expressions ----

    /// Any expression rule, `init` or `orelse_rhs`. Rules with one child and grouping parentheses
    /// (REP-5) are passed over in a loop, so the recursion here is no deeper than the tree.
    fn expr(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut n = n;
        loop {
            n = match n.children.as_slice() {
                [Cst::Node(only)] => only,
                [Cst::Tok(_), Cst::Node(only), Cst::Tok(_)] if n.rule_name() == "paren_expr" => only,
                _ => break,
            };
        }
        self.enter(n)?;
        let node = self.expr_form(n)?;
        self.level -= 1;
        Ok(node)
    }

    fn expr_form(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        match n.rule_name() {
            "expr" => self.tail_expr(n),
            "orelse_rhs" => self.transfer(n),
            "cond_expr" => self.cond_expr(n),
            "logic_expr" => self.logic_expr(n),
            "not_expr" => self.not_expr(n),
            "cmp_expr" | "arith_operand" => self.cmp_expr(n),
            "mul_term" => self.mul_term(n),
            "cast_expr" => self.cast_expr(n),
            "unary_expr" => self.unary_expr(n),
            "postfix_expr" => self.postfix_expr(n),
            "primary_expr" => Ok(self.name(n)),
            "literal" => Ok(self.literal(n)),
            "paren_expr" => self.tuple_expr(n),
            "array_expr" => self.array_expr(n),
            "closure_expr" => self.closure_expr(n),
            "fstring" => self.fstring(n),
            "match_construct" => Ok(Box::new(self.match_construct(n, true)?)),
            other => unreachable!("expression {other}"),
        }
    }

    /// `value orelse rhs`, `value orelse { ... }`, `value catch e => rhs` or `value catch e { ... }`.
    fn tail_expr(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        let value = self.expr(c.expect_node("cond_expr"))?;
        let mut tc = self.cur(c.expect_node("expr_tail"));
        if tc.tok("orelse").is_some() {
            let mut k = self.boxed(Kind::Orelse, n);
            k.set(f::ORELSE_VALUE, some(value));
            let rhs = match tc.node("block") {
                Some(b) => self.block(b)?,
                None => self.expr(tc.expect_node("orelse_rhs"))?,
            };
            k.set(f::ORELSE_RHS, some(rhs));
            return Ok(k);
        }
        tc.expect("catch");
        let mut k = self.boxed(Kind::Catch, n);
        k.set(f::CATCH_VALUE, some(value));
        k.set(f::CATCH_BINDER, text(self.only_text(tc.expect_node("catch_binder"))));
        tc.tok("=>");
        let handler = match tc.node("block") {
            Some(b) => self.block(b)?,
            None => self.expr(tc.expect_node("orelse_rhs"))?,
        };
        k.set(f::CATCH_HANDLER, some(handler));
        Ok(k)
    }

    /// A control transfer in the right-hand side of `orelse` or `catch`.
    fn transfer(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        match c.any_tok().expect("a keyword").text.as_str() {
            "fail" => {
                let mut k = self.boxed(Kind::CtlFail, n);
                k.set(f::CTL_FAIL_VALUE, some(self.expr(c.expect_node("expr"))?));
                Ok(k)
            }
            "return" => {
                let mut k = self.boxed(Kind::CtlReturn, n);
                if let Some(e) = c.node("expr") {
                    k.set(f::CTL_RETURN_VALUE, some(self.expr(e)?));
                }
                Ok(k)
            }
            "break" => Ok(Box::new(self.jump_stmt(n, Kind::CtlBreak, f::CTL_BREAK_LABEL))),
            _ => Ok(Box::new(self.jump_stmt(n, Kind::CtlContinue, f::CTL_CONTINUE_LABEL))),
        }
    }

    fn cond_expr(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        let mut k = self.boxed(Kind::Cond, n);
        k.set(f::COND_TEST, some(self.expr(c.expect_node("logic_expr"))?));
        c.expect("?");
        k.set(f::COND_THEN, some(self.expr(c.expect_node("logic_expr"))?));
        c.expect(":");
        k.set(f::COND_ELSE, some(self.expr(c.expect_node("logic_expr"))?));
        Ok(k)
    }

    /// A binary node over the operands `lhs`, whose text starts at `start`, and `rhs`, built from
    /// `last`. Spans come from the text, so they include the operands' parentheses.
    fn binary(&self, op: &str, start: u32, lhs: Box<Node>, rhs: Box<Node>, last: &CstNode) -> Box<Node> {
        let mut k = Box::new(Node::new(Kind::Binary));
        k.span = Span { start, end: self.span(last).end };
        k.set(f::BINARY_OP, word(Kind::Binary, f::BINARY_OP, op));
        k.set(f::BINARY_LHS, some(lhs));
        k.set(f::BINARY_RHS, some(rhs));
        k
    }

    fn logic_expr(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        let start = self.span(n).start;
        let mut acc = self.expr(c.expect_node("not_expr"))?;
        while let Some(t) = c.any_tok() {
            let last = c.expect_node("not_expr");
            let rhs = self.expr(last)?;
            acc = self.binary(&t.text, start, acc, rhs, last);
        }
        Ok(acc)
    }

    fn not_expr(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        c.expect("not");
        let operand = c.expect_node("unary_expr");
        self.unary("not", operand, n)
    }

    fn unary(&mut self, op: &str, operand: &'a CstNode, n: &'a CstNode) -> R<Box<Node>> {
        let mut k = self.boxed(Kind::Unary, n);
        k.set(f::UNARY_OP, word(Kind::Unary, f::UNARY_OP, op));
        k.set(f::UNARY_OPERAND, some(self.expr(operand)?));
        Ok(k)
    }

    /// `cmp_expr` with an operator, or `arith_operand` with one.
    fn cmp_expr(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        let start = self.span(n).start;
        let mut lhs = self.expr(c.expect_node("cast_expr"))?;
        if let Some(chain) = c.node("bit_chain") {
            return self.bit_chain(start, lhs, chain);
        }
        if let Some(chain) = c.node("arith_chain") {
            lhs = self.arith_chain(start, lhs, chain)?;
        }
        if c.tok("is").is_some() {
            let pattern = c.expect_node("pattern");
            let mut k = self.boxed(Kind::Is, n);
            k.set(f::IS_VALUE, some(lhs));
            k.set(f::IS_PATTERN, some(self.pattern(pattern)?));
            return Ok(k);
        }
        let op = if let Some(o) = c.node("cmp_op") {
            op_name(self.only_text(o))
        } else if let Some(t) = c.any_tok() {
            op_name(&t.text)
        } else {
            return Ok(lhs);
        };
        let last = c.expect_node("arith_operand");
        let rhs = self.expr(last)?;
        Ok(self.binary(op, start, lhs, rhs, last))
    }

    /// `mul_op unary (mul_op unary)* (add_op mul_term)*` or `add_op mul_term (add_op mul_term)*`.
    fn arith_chain(&mut self, start: u32, mut acc: Box<Node>, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        while let Some(op) = c.any_node() {
            let last = c.any_node().expect("an operand follows each operator");
            let rhs = self.expr(last)?;
            acc = self.binary(op_name(self.only_text(op)), start, acc, rhs, last);
        }
        Ok(acc)
    }

    fn mul_term(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        let start = self.span(n).start;
        let mut acc = self.expr(c.expect_node("cast_expr"))?;
        while let Some(op) = c.node("mul_op") {
            let last = c.expect_node("cast_expr");
            let rhs = self.expr(last)?;
            acc = self.binary(op_name(self.only_text(op)), start, acc, rhs, last);
        }
        Ok(acc)
    }

    fn bit_chain(&mut self, start: u32, mut acc: Box<Node>, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        while !c.done() {
            let op = match c.any_tok() {
                Some(t) => &t.text,
                None => self.only_text(c.expect_node("shift_op")),
            };
            let last = c.expect_node("cast_expr");
            let rhs = self.expr(last)?;
            acc = self.binary(op_name(op), start, acc, rhs, last);
        }
        Ok(acc)
    }

    /// `x as u64` is short for `u64.from(x)`.
    fn cast_expr(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        let start = self.span(n).start;
        let mut value = self.expr(c.expect_node("unary_expr"))?;
        while c.tok("as").is_some() {
            let ty = c.expect("IDENT");
            if !NUMBERS.contains(&ty.text.as_str()) {
                return Err(self.issue(n, "SYN-26", "`x as T` is short for `T.from(x)`, and only for the types of numbers and `char`"));
            }
            let whole = Span { start, end: ty.end as u32 };
            let mut arg = Node::new(Kind::Arg);
            arg.span = value.span;
            arg.set(f::ARG_VALUE, some(value));
            let mut name = Node::new(Kind::Name);
            name.span = Span { start: ty.start as u32, end: ty.end as u32 };
            name.set(f::NAME_NAME, text(&ty.text));
            let mut callee = Node::new(Kind::Dot);
            callee.span = name.span;
            callee.set(f::DOT_BASE, some(Box::new(name)));
            callee.set(f::DOT_MEMBER, text("from"));
            let mut call = Node::new(Kind::Call);
            call.span = whole;
            call.set(f::CALL_CALLEE, some(Box::new(callee)));
            call.set(f::CALL_ARGS, Value::List(vec![arg]));
            value = Box::new(call);
        }
        Ok(value)
    }

    fn unary_expr(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        let mut pc = self.cur(c.expect_node("prefix_op"));
        let op = match pc.any_tok().unwrap().text.as_str() {
            "-" => "neg",
            "~" => "bitnot",
            "*" => "deref",
            "try" => "try",
            "await" => "await",
            _ if pc.tok("mut").is_some() => "ref_mut",
            _ => "ref",
        };
        let operand = c.expect_node("unary_expr");
        self.unary(op, operand, n)
    }

    fn postfix_expr(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        let start = self.span(n).start;
        let mut acc = self.expr(c.expect_node("primary_expr"))?;
        while let Some(op) = c.node("postfix_op") {
            acc = self.postfix_op(start, acc, op)?;
        }
        Ok(acc)
    }

    fn postfix_op(&mut self, start: u32, base: Box<Node>, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        let mut k = match c.any_tok().expect("`.`, `(` or `[`").text.as_str() {
            "." => {
                let mut k = Node::new(Kind::Dot);
                k.set(f::DOT_BASE, some(base));
                k.set(f::DOT_MEMBER, text(self.only_text(c.expect_node("member"))));
                k
            }
            "(" if base.text_if(Kind::Name, f::NAME_NAME) == Some("todo") => self.todo(&mut c, n)?,
            "(" => {
                let mut k = Node::new(Kind::Call);
                k.set(f::CALL_CALLEE, some(base));
                k.set(f::CALL_ARGS, Value::List(self.args(&mut c)?));
                k
            }
            _ => {
                let mut k = Node::new(Kind::Index);
                k.set(f::INDEX_BASE, some(base));
                k.set(f::INDEX_ARGS, Value::List(self.args(&mut c)?));
                k
            }
        };
        k.span = Span { start, end: self.span(n).end };
        Ok(Box::new(k))
    }

    fn args(&mut self, c: &mut Cur<'a>) -> R<Vec<Node>> {
        let mut args = Vec::new();
        while let Some(a) = c.node("arg") {
            args.push(self.arg(a)?);
            c.tok(",");
        }
        Ok(args)
    }

    fn arg(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        let first = c.expect_node("expr");
        let value = self.expr(first)?;
        let mut k = self.node(Kind::Arg, n);
        if c.tok(":").is_none() {
            k.set(f::ARG_VALUE, some(value));
            return Ok(k);
        }
        let label = if value.kind == Kind::Name { value.text(f::NAME_NAME) } else { None };
        let Some(label) = label else {
            return Err(self.issue(first, "SYN-34", "the name of a named argument must be a bare identifier"));
        };
        k.set(f::ARG_NAME, text(label));
        k.set(f::ARG_VALUE, some(self.expr(c.expect_node("expr"))?));
        Ok(k)
    }

    /// An identifier, `self` or `Self`.
    fn name(&self, n: &'a CstNode) -> Box<Node> {
        let mut k = self.boxed(Kind::Name, n);
        k.set(f::NAME_NAME, text(self.only_text(n)));
        k
    }

    fn literal(&self, n: &'a CstNode) -> Box<Node> {
        let t = self.cur(n).any_tok().unwrap();
        let (kind, field, value) = match t.kind_name() {
            "INT" => (Kind::LitInt, f::LIT_INT_VALUE, text(&canonical_number(&t.text))),
            "BYTE" => (Kind::LitInt, f::LIT_INT_VALUE, text(&t.text)),
            "FLOAT" => (Kind::LitFloat, f::LIT_FLOAT_VALUE, text(&canonical_number(&t.text))),
            "STRING" => (Kind::LitStr, f::LIT_STR_VALUE, text(&t.text)),
            "BYTESTRING" => (Kind::LitBytes, f::LIT_BYTES_VALUE, text(&t.text)),
            "CSTRING" => (Kind::LitCstr, f::LIT_CSTR_VALUE, text(&t.text)),
            "CHAR" => (Kind::LitChar, f::LIT_CHAR_VALUE, text(&t.text)),
            _ => (Kind::LitBool, f::LIT_BOOL_VALUE, Value::Flag(t.text == "true")),
        };
        let mut k = self.boxed(kind, n);
        k.set(field, value);
        k
    }

    /// `paren_expr` that is not a pair of grouping parentheses.
    fn tuple_expr(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        c.expect("(");
        let mut elems = Vec::new();
        while let Some(e) = c.node("expr") {
            elems.push(*self.expr(e)?);
            c.tok(",");
        }
        let mut k = self.boxed(Kind::Tuple, n);
        k.set(f::TUPLE_ELEMS, Value::List(elems));
        Ok(k)
    }

    fn array_expr(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        c.expect("[");
        let mut elems = Vec::new();
        while let Some(e) = c.node("expr") {
            elems.push(*self.expr(e)?);
            if c.tok(";").is_some() {
                return self.array_repeat(elems.pop().unwrap(), c.expect_node("expr"), n);
            }
            c.tok(",");
        }
        let mut k = self.boxed(Kind::Array, n);
        k.set(f::ARRAY_ELEMS, Value::List(elems));
        Ok(k)
    }

    fn array_repeat(&mut self, value: Node, len: &'a CstNode, n: &'a CstNode) -> R<Box<Node>> {
        let mut k = self.boxed(Kind::ArrayRepeat, n);
        k.set(f::ARRAY_REPEAT_VALUE, some(value));
        k.set(f::ARRAY_REPEAT_LEN, some(self.expr(len)?));
        Ok(k)
    }

    fn closure_expr(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        let mut k = self.boxed(Kind::Closure, n);
        c.expect("fn");
        // `capture_list` is a flattened rule, so its brackets are the closure's children.
        if c.tok("[").is_some() {
            k.set(f::CLOSURE_CAPTURES, Value::List(self.captures(&mut c)));
        }
        k.set(f::CLOSURE_PARAMS, Value::List(self.params(&mut c)?));
        k.set(f::CLOSURE_FAILS, self.fails(&mut c)?);
        if let Some(e) = c.node("effects_clause") {
            // The default clause stays: without one, a closure has the effects of its body (EFF-9).
            k.set(f::CLOSURE_EFFECTS, some(self.effects(e)));
        }
        self.fn_ret(&mut c, &mut k, f::CLOSURE_RET, f::CLOSURE_RET_DEPS)?;
        k.set(f::CLOSURE_BODY, some(self.block(c.expect_node("block"))?));
        Ok(k)
    }

    fn captures(&self, c: &mut Cur<'a>) -> Vec<Node> {
        let mut captures = Vec::new();
        while let Some(cap) = c.node("capture") {
            captures.push(self.capture(cap));
            c.tok(",");
        }
        c.expect("]");
        captures
    }

    fn capture(&self, n: &'a CstNode) -> Node {
        let mut c = self.cur(n);
        let mut x = self.node(Kind::Capture, n);
        x.set(f::CAPTURE_MODE, word(Kind::Capture, f::CAPTURE_MODE, c.borrow_mode().unwrap_or("move")));
        x.set(f::CAPTURE_NAME, text(if c.tok("self").is_some() { "self" } else { &c.expect("IDENT").text }));
        x
    }

    /// `todo()` or `todo("what is missing")`. The name is reserved only as a call.
    fn todo(&mut self, c: &mut Cur<'a>, n: &'a CstNode) -> R<Node> {
        let args = self.args(c)?;
        let mut k = Node::new(Kind::Todo);
        let note = |a: &Node| a.node(f::ARG_VALUE).and_then(|v| v.text_if(Kind::LitStr, f::LIT_STR_VALUE).map(String::from)).filter(|_| a.text(f::ARG_NAME).is_none());
        match &args[..] {
            [] => {}
            [a] if note(a).is_some() => k.set(f::TODO_NOTE, Value::Text(note(a).expect("it is there"))),
            _ => return Err(self.issue(n, "SYN-39", "`todo` takes nothing, or a text that says what is missing")),
        }
        Ok(k)
    }

    fn fstring(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        c.expect("FSTRING_START");
        let mut parts = Vec::new();
        while let Some(p) = c.node("fstring_part") {
            parts.push(self.fstring_part(p)?);
        }
        let mut k = self.boxed(Kind::Fstring, n);
        k.set(f::FSTRING_PARTS, Value::List(parts));
        Ok(k)
    }

    fn fstring_part(&mut self, n: &'a CstNode) -> R<Node> {
        let mut c = self.cur(n);
        if let Some(t) = c.tok("FSTRING_TEXT") {
            let mut x = self.node(Kind::FstrText, n);
            x.set(f::FSTR_TEXT_VALUE, text(&t.text));
            return Ok(x);
        }
        self.enter(n)?;
        c.expect("FSTRING_OPEN");
        let mut x = self.node(Kind::FstrInterp, n);
        x.set(f::FSTR_INTERP_EXPR, some(self.expr(c.expect_node("expr"))?));
        if let Some(s) = c.tok("FSTRING_SPEC") {
            x.set(f::FSTR_INTERP_SPEC, text(&s.text));
        }
        self.level -= 1;
        Ok(x)
    }

    // ---- patterns ----

    /// A pattern. Like expressions, grouping parentheses are passed over in a loop.
    fn pattern(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut n = n;
        loop {
            n = match n.children.as_slice() {
                [Cst::Node(only)] if matches!(n.rule_name(), "pattern" | "pattern_atom") => only,
                [Cst::Tok(_), Cst::Node(only), Cst::Tok(_)] if n.rule_name() == "tuple_pattern" => only,
                _ => break,
            };
        }
        self.enter(n)?;
        let node = self.pattern_form(n)?;
        self.level -= 1;
        Ok(node)
    }

    fn pattern_form(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        match n.rule_name() {
            "pattern" => self.or_pattern(n),
            "literal_pattern" => Ok(self.literal_pattern(n)),
            "path_pattern" => self.path_pattern(n),
            "tuple_pattern" => self.tuple_pattern(n),
            _ => Ok(self.boxed(Kind::PatWild, n)),
        }
    }

    fn or_pattern(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        let mut alts = Vec::new();
        while let Some(a) = c.node("pattern_atom") {
            alts.push(*self.pattern(a)?);
            c.tok("|");
        }
        let mut k = self.boxed(Kind::PatOr, n);
        k.set(f::PAT_OR_ALTS, Value::List(alts));
        Ok(k)
    }

    fn literal_pattern(&self, n: &'a CstNode) -> Box<Node> {
        let mut c = self.cur(n);
        let lo = self.literal_value(c.expect_node("literal_value"));
        let Some(op) = c.any_tok() else {
            let mut k = self.boxed(Kind::PatLit, n);
            k.set(f::PAT_LIT_VALUE, Value::Text(lo));
            return k;
        };
        let mut k = self.boxed(Kind::PatRange, n);
        k.set(f::PAT_RANGE_LO, Value::Text(lo));
        k.set(f::PAT_RANGE_INCLUSIVE, Value::Flag(op.text == "..="));
        k.set(f::PAT_RANGE_HI, Value::Text(self.literal_value(c.expect_node("literal_value"))));
        k
    }

    fn literal_value(&self, n: &'a CstNode) -> String {
        let mut c = self.cur(n);
        if c.tok("-").is_some() {
            return format!("-{}", canonical_number(&c.expect("INT").text));
        }
        let t = c.any_tok().unwrap();
        if t.kind_name() == "INT" { canonical_number(&t.text) } else { t.text.clone() }
    }

    fn path_pattern(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        let path = c.dotted_path();
        match c.node("sub_patterns") {
            Some(subs) => self.ctor_pattern(n, path, subs),
            None => Ok(self.name_pattern(n, path)),
        }
    }

    /// A path without sub-patterns. One name in lower case binds, and one in upper case names a constant, as a
    /// longer path does (SYN-40).
    fn name_pattern(&self, n: &'a CstNode, mut path: Vec<String>) -> Box<Node> {
        let constant = |name: &str| name.contains(|c: char| c.is_ascii_uppercase()) && !name.contains(|c: char| c.is_ascii_lowercase());
        if path.len() == 1 && !constant(&path[0]) {
            let mut k = self.boxed(Kind::PatBind, n);
            k.set(f::PAT_BIND_NAME, Value::Text(path.remove(0)));
            return k;
        }
        let mut k = self.boxed(Kind::PatPath, n);
        k.set(f::PAT_PATH_PATH, Value::Texts(path));
        k
    }

    fn ctor_pattern(&mut self, n: &'a CstNode, path: Vec<String>, subs: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(subs);
        c.expect("(");
        let mut list = Vec::new();
        while let Some(sp) = c.node("sub_pattern") {
            list.push(*self.sub_pattern(sp)?);
            c.tok(",");
        }
        let mut k = self.boxed(Kind::PatCtor, n);
        k.set(f::PAT_CTOR_PATH, Value::Texts(path));
        k.set(f::PAT_CTOR_SUBS, Value::List(list));
        Ok(k)
    }

    /// `tuple_pattern` that is not a pair of grouping parentheses.
    fn tuple_pattern(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        c.expect("(");
        let mut elems = Vec::new();
        while let Some(p) = c.node("pattern") {
            elems.push(*self.pattern(p)?);
            c.tok(",");
        }
        let mut k = self.boxed(Kind::PatTuple, n);
        k.set(f::PAT_TUPLE_ELEMS, Value::List(elems));
        Ok(k)
    }

    fn sub_pattern(&mut self, n: &'a CstNode) -> R<Box<Node>> {
        let mut c = self.cur(n);
        if c.tok("..").is_some() {
            return Ok(self.boxed(Kind::PatRest, n));
        }
        let first = c.expect_node("pattern");
        let pattern = self.pattern(first)?;
        if c.tok(":").is_none() {
            return Ok(pattern);
        }
        let name = if pattern.kind == Kind::PatBind { pattern.text(f::PAT_BIND_NAME) } else { None };
        let Some(name) = name else {
            return Err(self.issue(first, "SYN-43", "a named sub-pattern starts with the field's bare name"));
        };
        let mut k = self.boxed(Kind::PatField, n);
        k.set(f::PAT_FIELD_NAME, text(name));
        k.set(f::PAT_FIELD_VALUE, some(self.pattern(c.expect_node("pattern"))?));
        Ok(k)
    }
}

/// The name of a binary operator in the schema (`binary.op`).
fn op_name(t: &str) -> &'static str {
    match t {
        "*" => "mul",
        "/" => "div",
        "%" => "rem",
        "+" => "add",
        "-" => "sub",
        "&" => "bitand",
        "|" => "bitor",
        "^" => "bitxor",
        "<<" => "shl",
        ">>" => "shr",
        "==" => "eq",
        "!=" => "ne",
        "<" => "lt",
        "<=" => "le",
        ">" => "gt",
        ">=" => "ge",
        ".." => "range",
        "..=" => "range_incl",
        other => unreachable!("operator {other}"),
    }
}
