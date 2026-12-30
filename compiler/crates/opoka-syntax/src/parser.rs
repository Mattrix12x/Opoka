//! The table-driven LL(1) parser (chapter 03, TD-049).
//!
//! It runs the algorithm of `Grammar.parse` in `specification/tools/opspec.py` on the table that
//! `opspec.py rust-table` generates from the normative grammar, so it accepts exactly the
//! grammar's language, and its first diagnostic for a file is the reference parser's message.
//! Beyond the reference it recovers at item level, as ARCHITECTURE §3.3 requires: an item that
//! fails to parse becomes an error node, and parsing continues with the next item (REP-7).
//!
//! The result is a concrete syntax tree: one node per named grammar rule, except list and
//! helper rules, whose children are flattened into the parent.

use crate::generated::{EOF, NONTERMINALS, PROD_LHS, PROD_START, PROD_SYMBOLS, START, TABLE, TERMINALS};
use crate::lexer::{self, Comment, LexError, TermId, Token, INVALID};
use std::sync::OnceLock;

const NT: u16 = 0x8000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    Sym(u16),
    Close,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Cst {
    Node(CstNode),
    /// A token, by index into the token list.
    Tok(u32),
    /// The tokens `start..end` of an item that failed to parse.
    Error(u32, u32),
}

#[derive(Debug, PartialEq, Eq)]
pub struct CstNode {
    /// The nonterminal id of a named grammar rule.
    pub rule: u16,
    /// The node's tokens, `first..end`.
    pub first: u32,
    pub end: u32,
    pub children: Vec<Cst>,
}

impl CstNode {
    fn new(rule: u16, first: usize) -> CstNode {
        CstNode { rule, first: first as u32, end: first as u32, children: Vec::new() }
    }
    pub fn rule_name(&self) -> &'static str {
        NONTERMINALS[self.rule as usize]
    }
}

/// Dropping is iterative, so a tree of any depth can be dropped.
impl Drop for CstNode {
    fn drop(&mut self) {
        let mut stack = std::mem::take(&mut self.children);
        while let Some(c) = stack.pop() {
            if let Cst::Node(mut n) = c {
                stack.append(&mut n.children);
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyntaxError {
    /// Index of the offending token.
    pub token: usize,
    pub line: u32,
    pub col: u32,
    /// The bytes of the offending token.
    pub offset: usize,
    pub end: usize,
    /// The rule that is broken: SYN-1, the grammar, unless a hint knows better.
    pub rule: &'static str,
    /// What was read, and the terminals that could have come instead, sorted by name. Both are
    /// empty when brackets nest too deep.
    pub found: String,
    pub expected: Vec<TermId>,
    /// What is wrong, without the position.
    pub message: String,
    pub hint: Option<String>,
}

/// The diagnostic exactly as the reference parser prints it.
impl std::fmt::Display for SyntaxError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}:{}: syntax error: {}", self.line, self.col, self.message)?;
        match &self.hint {
            Some(h) => write!(f, "\n  hint: {h}"),
            None => Ok(()),
        }
    }
}

pub struct Grammar {
    table: Vec<u16>,
    terms: usize,
    node_rule: Vec<bool>,
    /// The tokens that can start an element of each list that parsing can resume in.
    starts: [Vec<bool>; 5],
    phrase_first: Vec<(&'static str, Vec<TermId>)>,
}

pub fn grammar() -> &'static Grammar {
    static G: OnceLock<Grammar> = OnceLock::new();
    G.get_or_init(Grammar::build)
}

fn nt_id(name: &str) -> u16 {
    NONTERMINALS.iter().position(|n| *n == name).unwrap_or_else(|| panic!("no rule {name}")) as u16
}

/// The nonterminal of a rule, or of the repetition `rule*`, which the grammar's tables hold as a
/// helper `n ::= rule n | ` in the rule that uses it.
fn rule_id(name: &str) -> u16 {
    let Some(base) = name.strip_suffix('*') else { return nt_id(name) };
    let one = NT | nt_id(base);
    let repeats = |&p: &usize| Grammar::symbols(p) == [one, NT | PROD_LHS[p]];
    PROD_LHS[(0..PROD_LHS.len()).find(repeats).unwrap_or_else(|| panic!("the grammar has no `{name}`"))]
}

impl Grammar {
    fn build() -> Grammar {
        let terms = TERMINALS.len();
        let mut table = vec![0u16; NONTERMINALS.len() * terms];
        for &(n, t, p) in TABLE {
            table[n as usize * terms + t as usize] = p + 1;
        }
        let node_rule = NONTERMINALS
            .iter()
            .map(|n| {
                !(n.contains('#')
                    || n.ends_with("_list")
                    || n.ends_with("_rest")
                    || n.ends_with("_more")
                    || *n == "capture_items")
            })
            .collect();
        let mut g = Grammar { table, terms, node_rule, starts: Default::default(), phrase_first: Vec::new() };
        for list in List::ALL {
            let n = nt_id(list.element());
            g.starts[list as usize] = (0..terms as TermId).map(|t| g.prod(n, t).is_some()).collect();
        }
        // FIRST sets of the phrases that diagnostics summarise by name (`describe_expected`).
        // None of these rules is nullable, so a rule's table row is exactly its FIRST set.
        for (label, rule) in [("a statement", "stmt"), ("an item", "item"), ("an expression", "expr"), ("a type", "type"), ("a pattern", "pattern")] {
            let n = nt_id(rule);
            let first = (0..terms as TermId).filter(|&t| g.prod(n, t).is_some()).collect();
            g.phrase_first.push((label, first));
        }
        g
    }

    fn prod(&self, n: u16, t: TermId) -> Option<usize> {
        if t == INVALID {
            return None;
        }
        match self.table[n as usize * self.terms + t as usize] {
            0 => None,
            p => Some(p as usize - 1),
        }
    }

    fn symbols(p: usize) -> &'static [u16] {
        &PROD_SYMBOLS[PROD_START[p] as usize..PROD_START[p + 1] as usize]
    }

    /// Would a parser in state `stack` consume `t` as the next token? (`accepts_next`)
    fn accepts_next(&self, stack: &[Entry], t: TermId) -> bool {
        let mut below = stack.iter().rev().filter_map(|e| if let Entry::Sym(s) = e { Some(*s) } else { None });
        let mut top: Vec<u16> = Vec::new();
        while let Some(s) = top.pop().or_else(|| below.next()) {
            if s & NT == 0 {
                return s == t;
            }
            match self.prod(s & !NT, t) {
                None => return false,
                Some(p) => top.extend(Self::symbols(p).iter().rev()),
            }
        }
        false
    }

    /// The exact set of terminals that may come next in state `stack` (P5), sorted by name.
    fn viable(&self, stack: &[Entry]) -> Vec<TermId> {
        (0..self.terms as TermId).filter(|&t| self.accepts_next(stack, t)).collect()
    }

    /// `describe_expected` of the reference parser.
    pub fn describe_expected(&self, expected: &[TermId]) -> String {
        let mut labels = self.expected_labels(expected);
        match labels.len() {
            0 => "nothing (the parser cannot continue)".to_string(),
            1 => labels.pop().unwrap(),
            n => format!("{} or {}", labels[..n - 1].join(", "), labels[n - 1]),
        }
    }

    /// The names of terminals, as the grammar writes them.
    pub fn names(&self, terminals: &[TermId]) -> Vec<&'static str> {
        terminals.iter().map(|&t| lexer::term_name(t)).collect()
    }

    /// The expected terminals, with phrases such as "an expression" in place of their FIRST sets.
    pub fn expected_labels(&self, expected: &[TermId]) -> Vec<String> {
        let mut left: Vec<TermId> = expected.to_vec();
        let mut labels: Vec<String> = Vec::new();
        for (label, members) in &self.phrase_first {
            if !members.is_empty() && members.iter().all(|m| left.contains(m)) {
                labels.push(label.to_string());
                left.retain(|t| !members.contains(t));
            }
        }
        const GROUPS: &[(&str, &[&str])] = &[
            ("an assignment operator", &["=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>="]),
            ("a comparison", &["==", "!=", "<", "<=", ">", ">="]),
            ("an arithmetic operator", &["+", "-", "*", "/", "%"]),
            ("a bitwise operator", &["&", "|", "^", "<<", ">>"]),
        ];
        for (label, names) in GROUPS {
            let ids: Vec<TermId> = names.iter().map(|n| lexer::term_id(n)).collect();
            if ids.iter().all(|m| left.contains(m)) {
                labels.push(label.to_string());
                left.retain(|t| !ids.contains(t));
            }
        }
        left.sort_by_key(|&t| TERMINALS[t as usize]);
        for t in left {
            let name = TERMINALS[t as usize];
            if name.bytes().all(|b| b.is_ascii_uppercase() || b == b'_') {
                labels.push(name.to_string());
            } else {
                labels.push(format!("'{name}'"));
            }
        }
        labels
    }

    fn error(&self, tokens: &[Token], i: usize, expected: Vec<TermId>) -> SyntaxError {
        let tok = &tokens[i];
        let found = if tok.kind == EOF { "end of file".to_string() } else { format!("'{}'", tok.text) };
        let names: Vec<&str> = expected.iter().map(|&t| TERMINALS[t as usize]).collect();
        let (rule, hint) = crate::hints::parse_hint(tokens, i, &names).unzip();
        SyntaxError {
            token: i,
            line: tok.line,
            col: tok.col,
            offset: tok.start,
            end: tok.end,
            rule: rule.unwrap_or("SYN-1"),
            message: format!("unexpected {found}; expected {}", self.describe_expected(&expected)),
            found,
            expected,
            hint,
        }
    }
}

/// A list that parsing can resume in after an error in one of its elements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    Items,
    ImplMembers,
    TraitMembers,
    ExternMembers,
    Statements,
}

impl List {
    const ALL: [List; 5] = [List::Items, List::ImplMembers, List::TraitMembers, List::ExternMembers, List::Statements];

    /// The rule of one element.
    fn element(self) -> &'static str {
        match self {
            List::Items => "item",
            List::ImplMembers => "impl_member",
            List::TraitMembers => "trait_member",
            List::ExternMembers => "extern_member",
            List::Statements => "stmt",
        }
    }

    /// The rule of a run of elements, for `parse_fragment`.
    pub fn rule(self) -> &'static str {
        match self {
            List::Items => "item*",
            List::ImplMembers => "impl_member*",
            List::TraitMembers => "trait_member*",
            List::ExternMembers => "extern_member*",
            List::Statements => "stmt*",
        }
    }

    /// The list whose braces belong to a node of `rule`.
    fn inside(rule: &str) -> Option<List> {
        Some(match rule {
            "impl_item" => List::ImplMembers,
            "trait_item" => List::TraitMembers,
            "extern_item" => List::ExternMembers,
            "block" => List::Statements,
            _ => return None,
        })
    }
}

/// A list that is open at the current token.
struct Open {
    list: List,
    /// The state between two elements is the first `stack` entries, `frames` frames and `depth`
    /// brackets. It stays at the bottom while an element is parsed.
    stack: usize,
    frames: usize,
    depth: i32,
    /// The first token of the list.
    first: usize,
}

/// Where the parser resumes after an error, found from brackets and, where the text is indented,
/// from columns: an unclosed bracket is noticed long after the element that has it.
struct Resume<'a> {
    g: &'a Grammar,
    tokens: &'a [Token],
    /// How many more tokens recovery may look at. Without a limit, a text with many errors in many
    /// unclosed brackets would take quadratic time.
    work: usize,
}

impl Resume<'_> {
    /// Whether a token is the first on its line.
    fn fresh(&self, j: usize) -> bool {
        j == 0 || self.tokens[j - 1].line < self.tokens[j].line
    }
    fn starts(&self, list: List, j: usize) -> bool {
        let t = self.tokens[j].kind;
        t != INVALID && self.g.starts[list as usize][t as usize]
    }
    /// The column in which the elements of a list start. Items start in column 1.
    fn column(&self, open: &Open) -> u32 {
        if open.list == List::Items { 1 } else { self.tokens[open.first].col }
    }
    /// Whether an element visibly starts at `j`: on its own line, in the column of the list.
    fn visible(&self, open: &Open, j: usize) -> bool {
        self.fresh(j) && self.tokens[j].col == self.column(open) && self.starts(open.list, j)
    }

    /// Where to resume in `open`, after an error at token `i` in the element that starts at
    /// `start`. `None` means that the list ended without its `}`. With `back`, the answer may be
    /// a token before the error.
    fn after(&mut self, open: &Open, outer: Option<&Open>, start: usize, i: usize, back: bool) -> Option<usize> {
        let last = self.tokens.len() - 1;
        if self.work == 0 {
            // Only items are looked for, and each token is passed once.
            let next = (i.max(start + 1)..last).find(|&j| self.visible(open, j));
            return (open.list == List::Items).then_some(next.unwrap_or(last));
        }
        let (found, seen) = self.look(open, outer, start, i, back);
        self.work = self.work.saturating_sub(seen);
        found
    }

    /// The answer of `after`, with the number of tokens that were looked at.
    fn look(&self, open: &Open, outer: Option<&Open>, start: usize, i: usize, back: bool) -> (Option<usize>, usize) {
        let kind = |j: usize| self.tokens[j].kind_name();
        let ended = |j: usize| matches!(kind(j - 1), "}" | ";" | "{");
        // Columns say something only if inner lists are indented more than outer ones.
        let indented = outer.is_none_or(|o| self.column(open) > self.column(o));
        let left = |j: usize| outer.is_some_and(|o| indented && self.visible(o, j));
        if back && indented {
            // The element has an unclosed bracket if another one starts before the error, in this
            // list or an outer one. What follows an attribute is not a new element.
            for j in (start + 1..i).filter(|&j| ended(j)) {
                if self.visible(open, j) {
                    return (Some(j), i - start);
                }
                if left(j) {
                    return (None, i - start);
                }
            }
        }
        // The brackets that are open at the error, since the start of the element.
        let mut brackets: Vec<&'static str> = Vec::new();
        for j in start..i {
            track(&mut brackets, kind(j));
        }
        let mut over = false; // the broken element has ended
        let mut braces = brackets.iter().filter(|b| **b == "{").count();
        for j in i..self.tokens.len() {
            let in_braces = braces > 0;
            let seen = j - start + 1;
            if self.tokens[j].kind == EOF {
                return ((open.list == List::Items).then_some(j), seen);
            }
            if left(j) {
                return (None, seen);
            }
            // At least one token of the element is skipped.
            if j > start {
                let new_line = self.fresh(j) || ended(j);
                if self.visible(open, j) && (indented || !in_braces) {
                    return (Some(j), seen);
                }
                if brackets.is_empty() && new_line && self.starts(open.list, j) && (open.list != List::Statements || kind(j) != "{") {
                    return (Some(j), seen);
                }
            }
            if kind(j) == "}" && !in_braces && open.list != List::Items {
                // The brace of an indented list stands to the left of its elements. One that does
                // not belongs to the broken element, whose own `{` is missing.
                if !(indented && self.fresh(j) && self.tokens[j].col >= self.column(open)) {
                    return (Some(j), seen);
                }
            } else if over {
                return (Some(j), seen);
            }
            // A `;` outside braces ends a statement, whatever parentheses are left open.
            over = open.list == List::Statements && kind(j) == ";" && !in_braces && brackets.last() != Some(&"[");
            track(&mut brackets, kind(j));
            match kind(j) {
                "{" => braces += 1,
                "}" => braces = braces.saturating_sub(1),
                _ => {}
            }
            if over {
                brackets.clear();
            }
        }
        unreachable!("the last token is the end of the file")
    }
}

/// Follows the open brackets over one token.
fn track(brackets: &mut Vec<&'static str>, kind: &'static str) {
    match kind {
        "(" | "[" | "{" => brackets.push(kind),
        ")" if brackets.last() == Some(&"(") => _ = brackets.pop(),
        "]" if brackets.last() == Some(&"[") => _ = brackets.pop(),
        // A brace also closes the parentheses that were left open inside it.
        "}" => while brackets.pop().is_some_and(|b| b != "{") {},
        _ => {}
    }
}

/// The parser's stack, which remembers how it stood when the current token became the next one.
/// An LL(1) parser can notice an error a few expansions late, so the exact set of expected tokens
/// has to be computed from that earlier state. Only what has been popped since is kept, so long
/// and deeply nested programs parse in linear time.
struct Stack {
    entries: Vec<Entry>,
    /// `entries[..kept]` have not been touched since the last token.
    kept: usize,
    /// The other entries of the earlier state, topmost first.
    popped: Vec<Entry>,
}

impl Stack {
    fn new(entries: Vec<Entry>) -> Stack {
        Stack { kept: entries.len(), entries, popped: Vec::new() }
    }
    fn pop(&mut self) -> Option<Entry> {
        let e = self.entries.pop()?;
        if self.entries.len() < self.kept {
            self.kept = self.entries.len();
            self.popped.push(e);
        }
        Some(e)
    }
    fn push(&mut self, e: Entry) {
        self.entries.push(e);
    }
    fn expand(&mut self, production: usize) {
        self.entries.extend(Grammar::symbols(production).iter().rev().map(|&s| Entry::Sym(s)));
    }
    /// Goes back to the state between two elements of an open list, its first `len` entries. An
    /// error at the start of an element comes after some of them have been popped.
    fn back_to(&mut self, len: usize) {
        self.entries = self.before();
        self.entries.truncate(len);
        self.advance();
    }
    /// A token has been consumed.
    fn advance(&mut self) {
        self.kept = self.entries.len();
        self.popped.clear();
    }
    /// The state when the current token became the next one.
    fn before(&self) -> Vec<Entry> {
        self.entries[..self.kept].iter().chain(self.popped.iter().rev()).copied().collect()
    }
}

/// The result of parsing a module.
#[derive(Debug)]
pub struct Parsed {
    pub tokens: Vec<Token>,
    pub comments: Vec<Comment>,
    /// The `file` node. Declarations with errors are `Cst::Error`.
    pub root: CstNode,
    pub lex_errors: Vec<LexError>,
    /// The first error of each statement, member or item that has one, except at tokens that did
    /// not lex. They are in the order in which they were found.
    pub syntax_errors: Vec<SyntaxError>,
    /// For each syntax error, the part of its list that has to parse for the error to be gone.
    pub regions: Vec<Region>,
}

/// A run of elements of a list: the tokens `first..end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub list: List,
    pub first: usize,
    pub end: usize,
}

impl Parsed {
    /// The first diagnostic as the reference implementation prints it, if any. The reference
    /// lexes the whole file first, so a lexical error comes before any syntax error.
    pub fn first_error(&self) -> Option<String> {
        let lexical = self.lex_errors.first().map(LexError::to_string);
        lexical.or_else(|| self.syntax_errors.first().map(SyntaxError::to_string))
    }
    pub fn is_ok(&self) -> bool {
        self.lex_errors.is_empty() && self.syntax_errors.is_empty()
    }
}

/// The deepest that brackets may nest in a text (REP-20).
pub const MAX_BRACKETS: usize = 256;

/// How a token changes the depth of brackets.
fn bracket(t: TermId) -> i32 {
    match lexer::term_name(t) {
        "(" | "[" | "{" | "FSTRING_OPEN" => 1,
        ")" | "]" | "}" | "FSTRING_CLOSE" => -1,
        _ => 0,
    }
}

fn too_many_brackets(tokens: &[Token], i: usize) -> SyntaxError {
    let tok = &tokens[i];
    SyntaxError {
        token: i,
        line: tok.line,
        col: tok.col,
        offset: tok.start,
        end: tok.end,
        rule: "REP-20",
        found: String::new(),
        expected: Vec::new(),
        message: format!("brackets nest more than {MAX_BRACKETS} deep (REP-20)"),
        hint: None,
    }
}

/// Parses a whole module.
///
/// After an error the parser resumes in the innermost list where it can: at the next statement,
/// member or item. A declaration with an error in it becomes a `Cst::Error`; its other statements
/// are parsed only to find their errors.
pub fn parse(text: &str) -> Parsed {
    let (lexed, lex_errors) = lexer::lex_all(text);
    let g = grammar();
    let tokens = lexed.tokens;
    let (mut errors, mut regions) = (Vec::new(), Vec::new());
    // `file ::= item* EOF` is the only production of `file`, so it is expanded without looking at
    // the first token.
    let mut stack = Stack::new(vec![Entry::Close]);
    stack.expand(g.prod(START, EOF).expect("an empty file is valid"));
    stack.advance();
    let mut frames: Vec<CstNode> = vec![CstNode::new(START, 0)];
    let mut lists = vec![Open { list: List::Items, stack: stack.entries.len(), frames: 1, depth: 0, first: 0 }];
    // The frame of a declaration in which a statement has an error.
    let mut broken: Option<usize> = None;
    let mut resumed = usize::MAX;
    let mut work = 64 * tokens.len();
    let mut reread = 0; // tokens read again after going back, which is limited to keep this linear
    let mut depth = 0; // of brackets
    let mut i = 0usize;
    while let Some(e) = stack.pop() {
        let t = tokens.get(i).map_or(EOF, |t| t.kind);
        let error = match e {
            Entry::Close => {
                let mut n = frames.pop().unwrap();
                n.end = i as u32;
                let whole = broken != Some(frames.len());
                match frames.last_mut() {
                    Some(parent) if whole => parent.children.push(Cst::Node(n)),
                    Some(parent) => {
                        parent.children.push(Cst::Error(n.first, n.end));
                        broken = None;
                    }
                    None => return Parsed { tokens, comments: lexed.comments, root: n, lex_errors, syntax_errors: errors, regions },
                }
                continue;
            }
            Entry::Sym(s) if s & NT == 0 => {
                if s != t {
                    g.error(&tokens, i, g.viable(&stack.before()))
                } else if depth + bracket(t) > MAX_BRACKETS as i32 {
                    too_many_brackets(&tokens, i)
                } else {
                    depth += bracket(t);
                    let frame = frames.last_mut().unwrap();
                    frame.children.push(Cst::Tok(i as u32));
                    let inside = if matches!(tokens[i].kind_name(), "{" | "}") { List::inside(frame.rule_name()) } else { None };
                    i += 1;
                    stack.advance();
                    match inside {
                        Some(list) if bracket(t) > 0 => {
                            lists.push(Open { list, stack: stack.entries.len(), frames: frames.len(), depth, first: i });
                        }
                        Some(_) => _ = lists.pop(),
                        None => {}
                    }
                    continue;
                }
            }
            Entry::Sym(s) => {
                let n = s & !NT;
                match g.prod(n, t) {
                    Some(p) => {
                        if g.node_rule[n as usize] {
                            frames.push(CstNode::new(n, i));
                            stack.push(Entry::Close);
                        }
                        stack.expand(p);
                        continue;
                    }
                    None => g.error(&tokens, i, g.viable(&stack.before())),
                }
            }
        };
        let mut at = Resume { g, tokens: &tokens, work };
        // What nests too deep is not repaired from inside.
        let mut k = if error.rule == "REP-20" { 0 } else { lists.len() - 1 };
        let (start, j) = loop {
            let start = frames.get(lists[k].frames).map_or(i, |f| f.first as usize);
            match at.after(&lists[k], k.checked_sub(1).map(|o| &lists[o]), start, i, reread < 4 * tokens.len()) {
                Some(j) => break (start, j),
                None => k -= 1, // the module's own list always has an answer
            }
        };
        work = at.work;
        lists.truncate(k + 1);
        let open = &lists[k];
        // An error in the very token where parsing resumed says that this was the wrong place.
        if tokens[i].kind != INVALID && i != resumed {
            errors.push(error);
            regions.push(Region { list: open.list, first: start, end: j });
        }
        broken = broken.filter(|&b| b < open.frames);
        if open.list == List::Statements {
            let owner = lists.iter().rev().find(|o| o.list != List::Statements).expect("the module's list is open");
            broken = broken.or(Some(owner.frames));
        }
        frames.truncate(open.frames);
        if open.list != List::Statements && j > start {
            frames.last_mut().unwrap().children.push(Cst::Error(start as u32, j as u32));
        }
        stack.back_to(open.stack);
        depth = open.depth;
        reread += i.saturating_sub(j);
        (i, resumed) = (j, j);
    }
    unreachable!("the last entry closes the file")
}

/// An error in a text that is parsed on its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    Lexical(Box<LexError>),
    Syntax(Box<SyntaxError>),
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            ParseError::Lexical(e) => e.fmt(f),
            ParseError::Syntax(e) => e.fmt(f),
        }
    }
}

pub struct Fragment {
    /// The node of the rule. The nodes of a list are its children.
    pub node: CstNode,
    pub tokens: Vec<Token>,
    pub comments: Vec<Comment>,
}

/// Parses `text` as one phrase of a grammar rule, followed by the end of the input. `stmt*` stands
/// for any number of phrases of the rule `stmt`. Edits parse their new text this way (REP-16).
/// There is no recovery: the first error is returned.
pub fn parse_fragment(rule: &str, text: &str) -> Result<Fragment, ParseError> {
    let lexed = lexer::lex(text).map_err(|e| ParseError::Lexical(Box::new(e)))?;
    let g = grammar();
    let tokens = lexed.tokens;
    let n0 = rule_id(rule);
    let syntax = |e: SyntaxError| Err(ParseError::Syntax(Box::new(e)));
    let mut stack = Stack::new(vec![Entry::Sym(EOF), Entry::Sym(NT | n0)]);
    // A wrapper frame holds the result, so a fragment of a flattened rule still gets a node.
    let mut frames: Vec<CstNode> = vec![CstNode::new(n0, 0)];
    let mut depth = 0; // of brackets
    let mut i = 0usize;
    while let Some(e) = stack.pop() {
        let t = tokens.get(i).map_or(EOF, |t| t.kind);
        match e {
            Entry::Close => {
                let mut n = frames.pop().unwrap();
                n.end = i as u32;
                frames.last_mut().unwrap().children.push(Cst::Node(n));
            }
            Entry::Sym(s) if s & NT == 0 => {
                if s != t {
                    return syntax(g.error(&tokens, i, g.viable(&stack.before())));
                }
                depth += bracket(t);
                if depth > MAX_BRACKETS as i32 {
                    return syntax(too_many_brackets(&tokens, i));
                }
                if s != EOF {
                    frames.last_mut().unwrap().children.push(Cst::Tok(i as u32));
                }
                i += 1;
                stack.advance();
            }
            Entry::Sym(s) => {
                let n = s & !NT;
                let Some(p) = g.prod(n, t) else {
                    return syntax(g.error(&tokens, i, g.viable(&stack.before())));
                };
                if g.node_rule[n as usize] {
                    frames.push(CstNode::new(n, i));
                    stack.push(Entry::Close);
                }
                stack.expand(p);
            }
        }
    }
    let mut wrapper = frames.pop().unwrap();
    wrapper.end = tokens.len() as u32 - 1; // all but EOF
    let own_node = matches!(wrapper.children.as_slice(), [Cst::Node(n)] if n.rule == n0);
    let node = match wrapper.children.pop() {
        Some(Cst::Node(n)) if own_node => n,
        other => {
            wrapper.children.extend(other);
            wrapper
        }
    };
    Ok(Fragment { node, tokens, comments: lexed.comments })
}

/// Whether a phrase of `rule` can start with the first token of `text`.
pub fn can_start(rule: &str, text: &str) -> bool {
    let first = lexer::lex_all(text).0.tokens[0].kind;
    grammar().prod(rule_id(rule), first).is_some()
}

/// The answer to "is this a valid unfinished program, and what may come next?" (P5).
#[derive(Debug, PartialEq, Eq)]
pub enum Prefix {
    /// `complete`: the text can also end here.
    Valid { next: Vec<TermId>, complete: bool },
    LexError(Box<LexError>),
    SyntaxError(Box<SyntaxError>),
}

/// Treats `text` as the start of a phrase of `rule`, which for `file` is a module
/// (`opspec.py next`).
pub fn check_prefix(rule: &str, text: &str) -> Prefix {
    let tokens = match lexer::lex(text) {
        Ok(l) => l.tokens,
        Err(e) => return Prefix::LexError(Box::new(e)),
    };
    let g = grammar();
    let syntax = |e: SyntaxError| Prefix::SyntaxError(Box::new(e));
    let start = rule_id(rule);
    // Only `file` ends in EOF by itself.
    let bottom = if start == START { vec![] } else { vec![Entry::Sym(EOF)] };
    let mut stack = Stack::new([bottom, vec![Entry::Sym(NT | start)]].concat());
    let mut depth = 0; // of brackets
    for (i, tok) in tokens.iter().enumerate().take(tokens.len() - 1) {
        stack.advance();
        loop {
            let Some(Entry::Sym(s)) = stack.pop() else { unreachable!("no Close entries here") };
            if s & NT == 0 {
                if s != tok.kind {
                    return syntax(g.error(&tokens, i, g.viable(&stack.before())));
                }
                depth += bracket(s);
                if depth > MAX_BRACKETS as i32 {
                    return syntax(too_many_brackets(&tokens, i));
                }
                break;
            }
            let Some(p) = g.prod(s & !NT, tok.kind) else {
                return syntax(g.error(&tokens, i, g.viable(&stack.before())));
            };
            stack.expand(p);
        }
    }
    let mut next = g.viable(&stack.entries);
    next.retain(|&t| depth + bracket(t) <= MAX_BRACKETS as i32);
    let complete = next.contains(&EOF);
    Prefix::Valid { next, complete }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_left_sides_cover_every_nonterminal() {
        let mut seen = vec![false; NONTERMINALS.len()];
        for &n in PROD_LHS {
            seen[n as usize] = true;
        }
        assert!(seen.iter().all(|&s| s));
    }

    #[test]
    fn recovery_keeps_later_items() {
        let shape = |text: &str| -> String {
            let children = parse(text).root.children.iter().map(|c| match c {
                Cst::Node(n) => n.rule_name(),
                Cst::Error(..) => "ERROR",
                Cst::Tok(_) => "EOF",
            }).collect::<Vec<_>>();
            children.join(" ")
        };
        let p = parse("fn broken( {\n}\n\nfn good() {\n}\n");
        assert_eq!(p.syntax_errors.len(), 1);
        assert_eq!(shape("fn broken( {\n}\n\nfn good() {\n}\n"), "ERROR item EOF");
        // So do errors in the first token, and tokens that cannot be read.
        assert_eq!(shape("}\nfn good() {\n}\n"), "ERROR item EOF");
        assert_eq!(shape("fn a() {\n    x && y;\n}\n\nfn good() {\n}\n"), "ERROR item EOF");
        assert_eq!(shape("fn a() {\n    let s = \"abc;\n}\n\nfn good() {\n}\n"), "ERROR item EOF");
        assert_eq!(shape(""), "EOF");
        // An unreadable token is reported by the lexer, not again by the parser.
        let p = parse("fn a() {\n    x && y;\n}\n");
        assert_eq!((p.lex_errors.len(), p.syntax_errors.len()), (1, 0));
        // Carriage returns are reported once and cost nothing.
        let p = parse("fn a() {\r\n}\r\n");
        assert_eq!((p.lex_errors.len(), p.lex_errors[0].rule), (1, "LEX-2"));
        assert_eq!(shape("fn a() {\r\n}\r\n"), "item EOF");
    }

    #[test]
    fn fragments_parse_from_any_rule() {
        assert_eq!(parse_fragment("expr", "a + b * c").unwrap().node.rule_name(), "expr");
        assert!(parse_fragment("expr", "a + b &").is_err());
        assert_eq!(parse_fragment("type", "Vec[u8]").unwrap().node.rule_name(), "type");
        let count = |rule: &str, text: &str| parse_fragment(rule, text).unwrap().node.children.iter().filter(|c| matches!(c, Cst::Node(_))).count();
        assert_eq!(count("stmt*", "f(); g(); h();"), 3);
        assert_eq!(count("stmt*", ""), 0);
        assert_eq!(count("arg_list", "a, n: 1,"), 2);
        assert!(can_start("block", "{ }") && !can_start("block", "f()") && !can_start("expr", "&&"));
    }
}
