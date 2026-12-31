//! Fixes for lexical and syntax errors (chapter 14 §3). They come from two sources:
//!
//! - A *rewrite* turns the spelling of another language into Opoka's (chapter 03 §10). It is
//!   offered where a hint has recognised that spelling.
//! - Elsewhere a *search* tries every repair of one token at the error, and where the text is
//!   indented, the brace that its columns ask for.
//!
//! Every fix is tried before it is offered: the item is read again with the fix in it. A rewrite
//! may uncover the next mistake, so it only has to get the parser past the error and past each
//! change. A repair that was searched for could be right by accident, so it must leave the item
//! with fewer problems than before, in form as well as in syntax.
//!
//! A fix is graded `auto` only if the text could mean nothing else in Opoka; what the search finds
//! never is.

use crate::generated::EOF;
use crate::hints::{COMPARISON, OPERAND_END};
use crate::lexer::{lex_all, match_quoted, term_name, LexError, Token, INVALID};
use crate::parser::{parse, Cst, List, Parsed, Region, SyntaxError};
use opoka_diag::{Diagnostic, Fix, Grade, Lines, Replacement};
use std::cell::Cell;

/// At most this many fixes are offered for one error, the likeliest first.
const MOST: usize = 3;
/// How many tokens may be read again to try the fixes of one module. After that, errors have no
/// fixes. It is a number and not a time, so that a check always gives the same result (PRO-6).
pub const EFFORT: usize = 1_000_000;

fn replace(start: usize, end: usize, text: impl Into<String>) -> Replacement {
    Replacement { start, end, text: text.into() }
}

fn insert(at: usize, text: impl Into<String>) -> Replacement {
    replace(at, at, text)
}

fn auto(title: impl Into<String>, replace: Vec<Replacement>) -> Fix {
    Fix { title: title.into(), grade: Grade::Auto, replace }
}

fn review(title: impl Into<String>, replace: Vec<Replacement>) -> Fix {
    Fix { title: title.into(), grade: Grade::Review, replace }
}

// ---- lexical errors ----

/// How many characters are read again to try fixes for lexical errors. A long line with thousands of errors gets fixes for the first ones.
pub const READING: usize = 1 << 18;

/// Fixes for a lexical error. Each leaves fewer lexical errors than there were.
pub fn lexical(text: &str, parsed: &Parsed, e: &LexError, reading: &Cell<usize>) -> Vec<Fix> {
    let i = parsed.tokens.partition_point(|t| t.start < e.offset);
    let (start, end) = (e.offset, e.end);
    let at = &text[start..end];
    let previous = i.checked_sub(1).map(|k| &parsed.tokens[k]);
    let next = parsed.tokens.get(i + 1).map_or("", |t| t.kind_name());
    let after_operand = previous.is_some_and(|t| OPERAND_END.contains(&t.kind_name()));
    let spaced = |word: &str| {
        let before = if text[..start].ends_with([' ', '\n']) { "" } else { " " };
        let after = if text[end..].starts_with([' ', '\n']) { "" } else { " " };
        format!("{before}{word}{after}")
    };
    let one = |title: &str, new: &str| Some(auto(title, vec![replace(start, end, new)]));
    let rest = &text[start..];
    let line = rest.lines().next().unwrap_or("");
    let found = match (e.rule, at) {
        ("LEX-1", _) => one("remove the byte-order mark", ""),
        ("LEX-18", "&&") if after_operand => one("write `and`", &spaced("and")),
        ("LEX-18", "&&") => one("write two borrows apart", "& &"),
        ("LEX-18", "||") if after_operand => one("write `or`", &spaced("or")),
        ("LEX-18", "::") if next != "<" => one("write `.` in paths", "."),
        ("LEX-18", "!") if after_operand && let Some(f) = crate::macros::call(text, &parsed.tokens, i) => Some(f),
        ("LEX-18", "!") if after_operand && next == "(" => Some(review("call a function, without `!`", vec![replace(start, end, "")])),
        ("LEX-18", "!") if !after_operand => one("write `not`", "not "),
        ("LEX-18", "++" | "--") if next == ";" => {
            let op = if at == "++" { "+=" } else { "-=" };
            Some(auto(format!("write `{op} 1`"), vec![replace(previous.map_or(start, |t| t.end), end, format!(" {op} 1"))]))
        }
        ("LEX-18", "#") if rest.starts_with("#[") => attribute(text, start),
        ("LEX-18", "#") if rest.starts_with("# ") || line == "#" => one("write a comment with `//`", "//"),
        ("LEX-18", "/*") => line.trim_end().strip_prefix("/*").and_then(|l| l.strip_suffix("*/")).filter(|c| !c.contains("*/")).map(|inner| {
            auto("write a line comment", vec![replace(start, start + line.len(), format!("// {}", inner.trim()))])
        }),
        ("LEX-12", _) => {
            // The whole number: letters, digits and one point between digits.
            let b = rest.as_bytes();
            let digit = |k: usize| b.get(k).is_some_and(u8::is_ascii_digit);
            let part = |k: usize| b[k].is_ascii_alphanumeric() || b[k] == b'_' || b[k] == b'.' && digit(k - 1) && digit(k + 1) && !rest[..k].contains('.');
            let number = &rest[..(1..b.len()).find(|&k| !part(k)).unwrap_or(b.len())];
            // `1e9` of other languages
            let whole = b.iter().take_while(|c| c.is_ascii_digit() || **c == b'_').count();
            let sign = matches!(b.get(whole + 1), Some(b'+' | b'-')) as usize;
            if matches!(b.get(whole), Some(b'e' | b'E')) && digit(whole + 1 + sign) {
                Some(auto("write a float with a point: `1.0e9`", vec![replace(start + whole, start + whole + 1, ".0e")]))
            } else {
                suffix(number).map(|n| auto("write the suffix after `_`", vec![replace(start, start + number.len(), n)]))
            }
        }
        ("LEX-13", _) if rest.starts_with('\'') => match match_quoted(text, start) {
            Some(close) => Some(auto("write a string in double quotes", vec![replace(start, close, format!("\"{}\"", &text[start + 1..close - 1]))])),
            // `&'a T`, but not the declaration of `'a`, which goes with its brackets.
            None if previous.is_some_and(|t| t.kind_name() == "&") => {
                let name = rest[1..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).map_or(rest.len(), |n| n + 1);
                let space = rest[name..].starts_with(' ') as usize;
                Some(review("remove the lifetime", vec![replace(start, start + name + space, "")]))
            }
            None => None,
        },
        // `b'text'`, as Python writes bytes.
        ("LEX-16", _) if at.starts_with("b'") && at.len() > 4 && at.ends_with('\'') => {
            one("write a byte string in double quotes", &format!("b\"{}\"", at[2..at.len() - 1].replace('"', "\\\"")))
        }
        ("LEX-3", _) => look_alike(text, start),
        ("LEX-17", _) if e.message.contains("must be written '}}'") => Some(review("write `}}` for a brace in the text", vec![replace(start, end, "}}")])),
        _ => None,
    };
    // The error is gone if the lexer reads past the change. It may then find the next one. No token
    // goes on over the end of a line, so the line is all that has to be read again.
    found.into_iter().filter(Fix::is_ordered).filter(|f| {
        let (first, last) = (f.replace[0].start, f.replace.last().map_or(0, |r| r.end));
        let from = text[..first].rfind('\n').map_or(0, |n| n + 1);
        let to = text[last..].find('\n').map_or(text.len(), |n| last + n);
        let Some(left) = reading.get().checked_sub(to - from) else { return false };
        reading.set(left);
        let moved = f.replace.iter().map(|r| replace(r.start - from, r.end - from, r.text.clone())).collect();
        let fixed = Fix { replace: moved, ..f.clone() }.apply(&text[from..to]);
        let end = fixed.len() - (to - last); // of the change
        !lex_all(&fixed).1.iter().any(|e| e.offset >= first - from && e.offset < end.max(first - from + 1))
    }).collect()
}

/// `#[name(..)]` as `@name(..)`.
fn attribute(text: &str, at: usize) -> Option<Fix> {
    let inner = text[at..].strip_prefix("#[")?;
    let mut depth = 1;
    let (close, _) = inner.char_indices().find(|&(_, c)| {
        depth += (c == '[') as i32 - (c == ']') as i32;
        depth == 0
    })?;
    let end = at + 2 + close;
    Some(auto("write the attribute as `@name`", vec![replace(at, at + 2, "@"), replace(end, end + 1, "")]))
}

/// `255u8` as `255_u8`.
fn suffix(number: &str) -> Option<String> {
    ["i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize", "f32", "f64"].iter().find_map(|s| {
        let digits = number.strip_suffix(s)?;
        let whole = digits.starts_with(|c: char| c.is_ascii_digit()) && !digits.ends_with('_');
        // `0x1f32` ends in digits, not in a suffix.
        (whole && !(digits.starts_with("0x") && s.starts_with('f'))).then(|| format!("{digits}_{s}"))
    })
}

/// The ASCII spelling of a character that word processors and models put in its place.
fn look_alike(text: &str, at: usize) -> Option<Fix> {
    let c = text[at..].chars().next()?;
    let end = at + c.len_utf8();
    let new = match c {
        '\u{201c}' | '\u{2018}' => {
            // Quotes come in pairs.
            let (close, quote) = if c == '\u{201c}' { ('\u{201d}', "\"") } else { ('\u{2019}', "'") };
            let line = text[end..].lines().next()?;
            let k = end + line.find(close)?;
            return Some(auto("write straight quotes", vec![replace(at, end, quote), replace(k, k + close.len_utf8(), quote)]));
        }
        '\u{2010}'..='\u{2015}' | '\u{2212}' => "-",
        '\u{a0}' | '\u{2009}' | '\u{202f}' => " ",
        '\u{d7}' => "*",
        '\u{f7}' => "/",
        '\u{2264}' => "<=",
        '\u{2265}' => ">=",
        '\u{2260}' => "!=",
        '\u{2192}' => "->",
        '\u{21d2}' => "=>",
        '\u{2026}' => "..",
        _ => return None,
    };
    let title = if new == " " { "write an ASCII space".to_string() } else { format!("write `{new}`") };
    Some(auto(title, vec![replace(at, end, new)]))
}

// ---- syntax errors ----

/// Fixes for a syntax error. `effort` is what is left of the module's `EFFORT`.
pub fn syntax(text: &str, parsed: &Parsed, e: &SyntaxError, region: &Region, effort: &Cell<usize>) -> Vec<Fix> {
    if effort.get() == 0 {
        return Vec::new();
    }
    let s = Source { text, tokens: &parsed.tokens };
    let Some((first, end)) = s.item_around(parsed, region) else { return Vec::new() };
    // Trying one fix reads the item once.
    let cost = end - first;
    let spend = || {
        let left = effort.get();
        effort.set(left.saturating_sub(cost));
        left >= cost
    };
    let (from, to) = (s.tokens[first].start, s.tokens[end - 1].end.max(s.tokens[e.token.min(end)].start));
    let item = &text[from..to];
    // The item with the fix in it.
    let tried = |f: &Fix| -> Option<(String, Vec<Replacement>)> {
        debug_assert!(f.is_ordered(), "{f:?}");
        if !f.is_ordered() || !f.replace.iter().all(|r| from <= r.start && r.end <= to) || !spend() {
            return None;
        }
        let moved: Vec<Replacement> = f.replace.iter().map(|r| replace(r.start - from, r.end - from, r.text.clone())).collect();
        Some((Fix { replace: moved.clone(), ..f.clone() }.apply(item), moved))
    };
    let start = s.tokens[region.first].start.saturating_sub(from);
    let passes = |f: &Fix| {
        let Some((fixed, edits)) = tried(f) else { return false };
        let error = e.offset.saturating_sub(from);
        // Where the error and the ends of the edits are now.
        let (mut grown, mut now, mut ends) = (0isize, error as isize, Vec::new());
        for r in &edits {
            grown += r.text.len() as isize - (r.end - r.start) as isize;
            ends.push((r.end as isize + grown - r.text.len() as isize, r.end as isize + grown));
            if r.end <= error {
                now = error as isize + grown;
            }
        }
        problems(&fixed, false).into_iter().filter(|&(p, _)| p >= start).all(|(p, known)| {
            let touches = |&(a, b): &(isize, isize)| p as isize >= a && (p as isize <= b || fixed[b as usize..p].trim().is_empty());
            // Another habit may begin where this one ends: `P { a: 1 }` as the last expression.
            p as isize > now && (known || !ends.iter().any(touches))
        })
    };
    let before = if spend() { problems(item, true).len() } else { 0 };
    let better = |f: &Fix| tried(f).is_some_and(|(fixed, _)| problems(&fixed, true).len() < before);
    let rewritten: Vec<Fix> = s.rewrite(e).into_iter().filter(passes).take(MOST).collect();
    // Where a word of another language is the mistake, its hint says more than a search could find. A
    // sign may still be a slip, except in `.red`, where a name is missing that only the author knows.
    let missing = e.hint.as_ref().is_none_or(|h| h.contains("missing"));
    if !rewritten.is_empty() || !missing && (e.rule == "TYP-16" || !STRUCTURE.contains(&s.kind(e.token))) {
        return rewritten;
    }
    // The same tokens again are the same fix.
    let mut seen: Vec<Vec<String>> = Vec::new();
    let mut fixes = Vec::new();
    for f in s.search(e, region) {
        if fixes.len() == MOST {
            break;
        }
        if better(&f) {
            let shape = tried(&f).map(|(fixed, _)| lex_all(&fixed).0.tokens.into_iter().map(|t| t.text).collect()).unwrap_or_default();
            if !seen.contains(&shape) {
                seen.push(shape);
                fixes.push(f);
            }
        }
    }
    fixes
}

/// Where the problems of one or more items are, and whether a hint recognises each: those of
/// syntax, and those of form if asked.
fn problems(text: &str, form: bool) -> Vec<(usize, bool)> {
    let parsed = parse(text);
    let built = crate::tree::build(&parsed, text);
    let mut at: Vec<(usize, bool)> = parsed.lex_errors.iter().map(|e| (e.offset, false)).collect();
    at.extend(parsed.syntax_errors.iter().map(|e| (e.offset, e.rule != "SYN-1")));
    at.extend(built.issues.iter().map(|i| (i.offset, false)));
    if form {
        at.extend(crate::form::check(&built.root, &parsed.tokens, &crate::cfg::Build::default()).iter().map(|d| (d.start, false)));
    }
    at
}

struct Source<'a> {
    text: &'a str,
    tokens: &'a [Token],
}

/// Operands joined by binary operators at one level of nesting: tokens `a..b` of each operand, and
/// the operators between them.
struct Chain {
    operands: Vec<(usize, usize)>,
    ops: Vec<usize>,
}

impl Source<'_> {
    /// Whether a token is the first on its line.
    fn fresh(&self, k: usize) -> bool {
        k == 0 || self.tokens[k - 1].line < self.tokens[k].line
    }

    /// The column in which a token's line starts.
    fn margin(&self, k: usize) -> u32 {
        (0..=k).rev().find(|&j| self.fresh(j)).map_or(1, |j| self.tokens[j].col)
    }

    /// The tokens of the item with an error. A wrong brace ends an item too early or too late, so
    /// where items start in column 1, that decides.
    fn item_around(&self, parsed: &Parsed, region: &Region) -> Option<(usize, usize)> {
        let starts = |k: usize| self.fresh(k) && self.tokens[k].col == 1 && !matches!(self.kind(k), "}" | ")" | "]" | "{" | "EOF");
        let ended = |k: usize| k == 0 || matches!(self.kind(k - 1), "}" | ";");
        if let Some(first) = (0..=region.first).rev().find(|&k| starts(k) && ended(k)) {
            let last = self.tokens.len() - 1;
            let end = (first + 1..last).find(|&k| starts(k) && ended(k)).unwrap_or(last);
            // An item ends in `}` or `;`; without one it was the wrong place to start.
            if end > region.first {
                return Some((first, end));
            }
        }
        let range = |c: &Cst| match c {
            Cst::Node(n) => (n.first as usize, n.end as usize),
            Cst::Error(first, end) => (*first as usize, *end as usize),
            Cst::Tok(i) => (*i as usize, *i as usize),
        };
        parsed.root.children.iter().map(range).find(|r| (r.0..r.1).contains(&region.first))
    }

    fn kind(&self, i: usize) -> &'static str {
        self.tokens.get(i).map_or("EOF", |t| t.kind_name())
    }
    fn slice(&self, first: usize, end: usize) -> &str {
        &self.text[self.tokens[first].start..self.tokens[end - 1].end]
    }
    /// The token that closes the bracket at `open`.
    fn matching(&self, open: usize) -> Option<usize> {
        let mut depth = 0;
        (open..self.tokens.len()).find(|&k| {
            depth += matches!(self.kind(k), "(" | "[" | "{") as i32 - matches!(self.kind(k), ")" | "]" | "}") as i32;
            depth == 0
        })
    }
    /// The bracket that the one at `close` closes.
    fn opening(&self, close: usize) -> Option<usize> {
        let mut depth = 0;
        (0..=close).rev().find(|&k| {
            depth += matches!(self.kind(k), ")" | "]" | "}") as i32 - matches!(self.kind(k), "(" | "[" | "{") as i32;
            depth == 0
        })
    }

    /// The first token of the postfix expression that ends with the token `last`.
    fn postfix_start(&self, last: usize) -> Option<usize> {
        let mut k = last;
        loop {
            match self.kind(k) {
                ")" | "]" => {
                    k = self.opening(k)?;
                    // What is called or indexed, if anything.
                    if !k.checked_sub(1).is_some_and(|j| matches!(self.kind(j), "IDENT" | "self" | "Self" | ")" | "]")) {
                        return Some(k);
                    }
                    k -= 1;
                }
                "IDENT" | "self" | "Self" | "INT" | "STRING" | "FLOAT" | "CHAR" | "BYTE" => match k.checked_sub(2).filter(|_| self.kind(k - 1) == ".") {
                    Some(before) => k = before,
                    None => return Some(k),
                },
                _ => return None,
            }
        }
    }

    /// The rewrites that belong to a hint, the likeliest first.
    fn rewrite(&self, e: &SyntaxError) -> Vec<Fix> {
        let i = e.token;
        let tok = &self.tokens[i];
        let Some(prev) = i.checked_sub(1).map(|k| &self.tokens[k]) else {
            return self.keyword(tok).or_else(|| self.exported(i)).into_iter().collect();
        };
        let word = |title: &str, new: &str| Some(auto(title, vec![replace(tok.start, tok.end, new)]));
        let one = match (e.rule, tok.kind_name()) {
            ("SYN-3" | "SYN-6" | "SYN-5", "IDENT") => self.keyword(tok),
            ("SYN-3", ";") => word("remove the `;`", ""),
            ("SYN-5", "(") => self.matching(i).map(|close| auto("write `internal`", vec![replace(prev.start, self.tokens[close].end, "internal")])),
            ("SYN-6", "{") => self.imports(i),
            ("SYN-7", ";") if self.kind(i - 2) == "struct" => word("give it no fields", " { }"),
            ("SYN-7", ";") => self.separators(i),
            ("SYN-7", "{") => self.payload(i),
            ("SYN-8", "mut") => word("write `var`", "var"),
            ("SYN-9", ":") => word("write `->`", " ->"),
            ("SYN-9", "fails" | "effects") => self.clause(i),
            ("SYN-12", ":") => self.receiver(i),
            ("ERR-9", _) => Some(auto("write `let`", vec![insert(tok.start, "let ")])),
            ("ATT-6", _) => self.exported(i),
            ("SYN-45", _) => self.calculated(i),
            // The value of an arm belongs to its `match`, not to the function.
            ("SYN-15", "}") if e.hint.as_ref().is_some_and(|h| h.starts_with("an arm")) => return Vec::new(),
            ("SYN-15", "}") => return self.tail(i),
            ("SYN-16", "mut") => Some(auto("declare it with `var`", vec![replace(prev.start, tok.end, "var")])),
            ("SYN-16", _) => return self.declaration(i),
            ("SYN-17", "=") => Some(review("compare with `==`", vec![replace(tok.start, tok.end, "==")])),
            ("SYN-18", "let") if self.kind(i - 1) == "while" => self.while_let(i),
            ("SYN-18", "let") => self.if_let(i),
            ("SYN-18", _) if prev.text.starts_with("el") => Some(auto("write `else if`", vec![replace(prev.start, prev.end, "else if")])),
            ("SYN-19", ";") => word("end the arm with `,`", ","),
            // `for &(a, b) in list`: a pattern borrows the parts of what is borrowed, and `*a` reads them.
            ("SYN-1" | "SYN-21", "&") if e.message.contains("expected a pattern") => Some(auto("take the parts as borrows", vec![replace(tok.start, tok.end, "")])),
            ("SYN-21", _) => self.counting_loop(i),
            ("SYN-22", _) => Some(auto("write `fail`", vec![replace(prev.start, prev.end, "fail")])),
            ("SYN-27", _) => self.comparisons(i),
            ("SYN-28", _) => self.negated(i),
            ("SYN-47", "not") => self.is_not(i),
            ("SYN-29" | "SYN-30", _) => return self.grouping(i),
            ("SYN-31", "if") => self.conditional(i),
            ("SYN-33", "await") => self.suffix_word(i - 1, i, "await"),
            ("SYN-33", _) => self.suffix_word(i - 1, i - 1, "try"),
            ("SYN-35", "{") => self.construction(i),
            ("SYN-35", _) => Some(review("remove `new`", vec![replace(prev.start, tok.start, "")])),
            // `in **x`: one star covers all that `x` refers to.
            ("SYN-1", "*") if prev.text == "*" && self.kind(i - 2) == "in" => word("write one `*`", ""),
            ("SYN-20", "match") => self.match_first(i),
            ("SYN-37", "]") => Some(auto("remove the brackets", vec![replace(prev.start, self.tokens.get(i + 1).map_or(tok.end, |t| t.start), "")])),
            ("SYN-44", "]") => self.view(i),
            ("SYN-44" | "SYN-36", _) => self.angle_brackets(if tok.kind_name() == "<" { i } else { i.saturating_sub(2) }),
            ("SYN-1", "->") if e.hint.is_some() => word("write `.`", "."),
            ("SYN-1", _) if e.hint.is_some() && prev.text == "assert" => self.called(i),
            ("SYN-1", ".." | "..=") if matches!(prev.kind_name(), "[" | "in") => Some(auto("start at 0", vec![insert(tok.start, "0")])),
            ("SYN-1", "]") if prev.kind_name() == ".." => self.to_the_end(i),
            ("FFI-4", _) => i.checked_sub(3).map(|k| auto("remove `unsafe`", vec![replace(self.tokens[k].start, self.tokens[k + 1].start, "")])),
            ("CMP-7", "not") if self.kind(i + 1) == "(" => word("write `none`", "none"),
            ("CMP-7", "=" | "==") => self.predicate(i),
            ("FFI-7", "...") => {
                let first = if prev.kind_name() == ":" { i.checked_sub(2) } else { Some(i - 1) };
                first.map(|k| auto("write `...` alone", vec![replace(self.tokens[k].start, tok.end, "...")]))
            }
            ("LEX-11", _) => Some(auto("write a digit after the point", vec![insert(prev.end, "0")])),
            _ => None,
        };
        one.into_iter().collect()
    }

    /// `x[a..]` as `x[a..x.len()]`.
    fn to_the_end(&self, i: usize) -> Option<Fix> {
        let open = self.opening(i).filter(|&k| k > 0)?;
        let first = self.postfix_start(open - 1)?;
        let base = self.slice(first, open);
        // It is evaluated twice then, which changes nothing for places and views.
        let quiet = (first..open).all(|k| match self.kind(k) {
            "IDENT" => self.kind(k + 1) != "(" || matches!(self.tokens[k].text.as_str(), "span" | "span_mut" | "as_str" | "as_bytes"),
            x => matches!(x, "." | "self" | "(" | ")"),
        });
        let grade = if quiet { Grade::Auto } else { Grade::Review };
        Some(Fix { title: format!("end at `{base}.len()`"), grade, replace: vec![insert(self.tokens[i].start, format!("{base}.len()"))] })
    }

    /// `target_os = "linux"` as `os("linux")`.
    fn predicate(&self, i: usize) -> Option<Fix> {
        let (name, value) = (self.tokens.get(i - 1)?, self.tokens.get(i + 1)?);
        let known = match name.text.as_str() {
            "target_os" => "os",
            "target_arch" => "arch",
            "target_pointer_width" => "pointer_width",
            x @ ("os" | "arch" | "pointer_width" | "target_feature" | "feature") => x,
            _ => return None,
        };
        let inside = if known == "pointer_width" { value.text.trim_matches('"') } else { &value.text };
        let new = format!("{known}({inside})");
        Some(auto(format!("write `{new}`"), vec![replace(name.start, value.end, new)]))
    }

    /// `self: &mut Self` as `&mut self`.
    fn receiver(&self, i: usize) -> Option<Fix> {
        let borrow = self.kind(i + 1) == "&";
        let exclusive = borrow && self.kind(i + 2) == "mut";
        let ty = i + 1 + borrow as usize + exclusive as usize;
        if !matches!(self.kind(ty), "Self" | "IDENT") || !matches!(self.kind(ty + 1), "," | ")") {
            return None;
        }
        let new = if exclusive { "&mut self" } else if borrow { "&self" } else { "self" };
        Some(auto(format!("write `{new}`"), vec![replace(self.tokens[i - 1].start, self.tokens[ty].end, new)]))
    }

    /// Braces around the calculation of an array's length or of a constant argument.
    fn calculated(&self, i: usize) -> Option<Fix> {
        let mut depth = 0;
        let mut outside = |j: usize, open: i32| {
            depth += open * (matches!(self.kind(j), "(" | "[" | "{") as i32 - matches!(self.kind(j), ")" | "]" | "}") as i32);
            depth < 0 || depth == 0 && matches!(self.kind(j), ";" | ",")
        };
        let first = (0..i).rev().find(|&j| outside(j, -1))? + 1;
        depth = 0;
        let mut outside = |j: usize| {
            depth += matches!(self.kind(j), "(" | "[" | "{") as i32 - matches!(self.kind(j), ")" | "]" | "}") as i32;
            depth < 0 || depth == 0 && matches!(self.kind(j), ";" | ",")
        };
        let end = (i..self.tokens.len()).find(|&j| outside(j))?;
        (self.kind(end) == "]" || self.kind(end) == ",").then(|| auto("write braces around it", vec![insert(self.tokens[first].start, "{"), insert(self.tokens[end - 1].end, "}")]))
    }

    /// Parentheses around everything up to the end of the statement.
    fn called(&self, i: usize) -> Option<Fix> {
        let mut depth = 0;
        let end = (i..self.tokens.len()).find(|&j| {
            depth += matches!(self.kind(j), "(" | "[" | "{") as i32 - matches!(self.kind(j), ")" | "]" | "}") as i32;
            depth < 0 || depth == 0 && matches!(self.kind(j), ";" | ",")
        })?;
        let (before, last) = (self.tokens[i - 1].end, self.tokens[end - 1].end);
        (self.kind(end) == ";").then(|| auto("write the parentheses", vec![replace(before, self.tokens[i].start, "("), insert(last, ")")]))
    }

    /// `pub export "c" fn f` as `pub extern "c" fn f` with an attribute.
    fn exported(&self, i: usize) -> Option<Fix> {
        let f = i + 1 + (self.kind(i + 1) == "STRING") as usize;
        if self.tokens[i].text != "export" || self.kind(f) != "fn" || self.kind(f + 1) != "IDENT" {
            return None;
        }
        let start = if i > 0 && self.kind(i - 1) == "pub" { i - 1 } else { i };
        let new = format!("@export(\"{}\")\npub extern \"c\"", self.tokens[f + 1].text);
        Some(auto("mark what is exported", vec![replace(self.tokens[start].start, self.tokens[f - 1].end, new)]))
    }

    /// A word that starts a declaration in another language.
    fn keyword(&self, tok: &Token) -> Option<Fix> {
        let new = match tok.text.as_str() {
            "def" | "func" | "function" | "fun" => "fn",
            "interface" => "trait",
            "import" | "using" => "use",
            "public" => "pub",
            _ => return None,
        };
        Some(auto(format!("write `{new}`"), vec![replace(tok.start, tok.end, new)]))
    }

    /// `use a.{b, c};` as two imports.
    fn imports(&self, i: usize) -> Option<Fix> {
        let (first, close) = ((0..i).rev().find(|&k| self.kind(k) == "use")?, self.matching(i)?);
        if self.kind(close + 1) != ";" {
            return None;
        }
        let path = self.slice(first, i - 1);
        let names: Vec<&str> = self.text[self.tokens[i].end..self.tokens[close].start].split(',').map(str::trim).filter(|n| !n.is_empty()).collect();
        if names.is_empty() || names.iter().any(|n| n.contains(['{', '*', '\n'])) {
            return None;
        }
        let lines: Vec<String> = names.iter().map(|n| if *n == "self" { format!("{path};") } else { format!("{path}.{n};") }).collect();
        Some(auto("import each name on its own", vec![replace(self.tokens[first].start, self.tokens[close + 1].end, lines.join("\n"))]))
    }

    /// The `;` between the fields of a struct.
    fn separators(&self, i: usize) -> Option<Fix> {
        let open = (0..i).rev().find(|&k| self.kind(k) == "{")?;
        let mut depth = 0;
        let mut all = Vec::new();
        for k in open + 1..self.matching(open)? {
            depth += matches!(self.kind(k), "(" | "[" | "{") as i32 - matches!(self.kind(k), ")" | "]" | "}") as i32;
            if depth == 0 && self.kind(k) == ";" {
                all.push(replace(self.tokens[k].start, self.tokens[k].end, ","));
            }
        }
        Some(auto("separate the fields with `,`", all))
    }

    /// The braces of a variant's payload as parentheses.
    fn payload(&self, i: usize) -> Option<Fix> {
        let close = self.matching(i)?;
        let end = if self.kind(close - 1) == "," { self.tokens[close - 1].start } else { self.tokens[close - 1].end };
        let start = self.tokens[i - 1].end;
        Some(auto("write the payload in parentheses", vec![replace(start, self.tokens[i + 1].start, "("), replace(end, self.tokens[close].end, ")")]))
    }

    /// Moves a clause that comes too late in a signature in front of what it must precede.
    fn clause(&self, i: usize) -> Option<Fix> {
        let end = match self.kind(i) {
            "effects" => self.matching(i + 1)? + 1,
            _ => {
                let mut k = i + 1;
                while matches!(self.kind(k), "IDENT" | "." | "[") {
                    k = if self.kind(k) == "[" { self.matching(k)? + 1 } else { k + 1 };
                }
                k
            }
        };
        let start = (0..i).rev().find(|&k| self.kind(k) == "fn")?;
        let params = (start..i).find(|&k| self.kind(k) == "(")?;
        let mut at = self.matching(params)? + 1;
        // `effects` stays behind `fails`.
        if self.kind(i) == "effects" && self.kind(at) == "fails" {
            at = (at..i).find(|&k| matches!(self.kind(k), "effects" | "->"))?;
        }
        if at >= i {
            return None; // it is not in a signature after all
        }
        let from = self.tokens[i - 1].end;
        let title = format!("move `{}` in front of `{}`", self.kind(i), self.kind(at));
        Some(auto(title, vec![insert(self.tokens[at].start, format!("{} ", self.slice(i, end))), replace(from, self.tokens[end - 1].end, "")]))
    }

    /// The last expression of a block, which Rust gives as the block's value.
    fn tail(&self, i: usize) -> Vec<Fix> {
        let mut depth = 0;
        let mut start = i;
        for k in (0..i).rev() {
            let closes = matches!(self.kind(k), ")" | "]" | "}");
            // A `}` with an expression after it ends the statement before.
            if depth == 0 && (self.kind(k) == ";" || self.kind(k) == "}" && k + 1 < i && !matches!(self.kind(k + 1), "." | "(" | "[")) {
                break;
            }
            depth += closes as i32 - matches!(self.kind(k), "(" | "[" | "{") as i32;
            if depth < 0 {
                break;
            }
            start = k;
        }
        if start >= i || matches!(self.kind(start), "if" | "for" | "while" | "match" | "loop" | "defer" | "unsafe") {
            return Vec::new();
        }
        let (first, last) = (&self.tokens[start], &self.tokens[i - 1]);
        let statement = matches!(self.kind(start), "let" | "var" | "return" | "fail" | "break" | "continue");
        let assigns = (start..i).any(|k| self.kind(k).len() > 1 && self.kind(k).ends_with('=') && !COMPARISON.contains(&self.kind(k)) || self.kind(k) == "=");
        let returned = |grade| Fix { title: "return the value".into(), grade, replace: vec![insert(first.start, "return "), insert(last.end, ";")] };
        let ended = |grade| Fix { title: "end the statement with `;`".into(), grade, replace: vec![insert(last.end, ";")] };
        // Is this brace where the block ends? If not, the brace may be the mistake.
        let open = self.opening(i).unwrap_or(0);
        let placed = self.tokens[open].line == self.tokens[i].line || self.fresh(i) && self.tokens[i].col == self.margin(open);
        let sure = if placed { Grade::Auto } else { Grade::Review };
        let (body, result) = self.function(i);
        let calls = self.kind(i - 1) == ")";
        match (body, result) {
            _ if assigns || statement => vec![ended(sure)],
            (true, true) => vec![returned(sure)],
            (true, false) => vec![ended(sure)],
            (false, true) if calls => vec![returned(Grade::Review), ended(Grade::Review)],
            (false, true) => vec![returned(Grade::Review)],
            (false, false) => vec![ended(sure)],
        }
    }

    /// Whether the block that ends at `close` is the body of a function, and whether the function
    /// around it has a result.
    fn function(&self, close: usize) -> (bool, bool) {
        let mut body = true;
        let mut open = self.opening(close);
        while let Some(k) = open {
            // Back over the header to `fn`.
            let mut depth = 0;
            let mut result = false;
            let mut j = k;
            while j > 0 {
                j -= 1;
                let kind = self.kind(j);
                if depth == 0 && matches!(kind, ";" | "{" | "}") {
                    break;
                }
                depth += matches!(kind, ")" | "]" | "}") as i32 - matches!(kind, "(" | "[" | "{") as i32;
                result |= depth == 0 && kind == "->";
                if depth == 0 && kind == "fn" {
                    return (body, result);
                }
                if depth < 0 {
                    break;
                }
            }
            body = false;
            // The block around this one.
            let mut depth = 0;
            open = (0..k).rev().find(|&j| {
                depth += (self.kind(j) == "}") as i32 - (self.kind(j) == "{") as i32;
                depth < 0
            });
        }
        (body, false)
    }

    /// A variable declared without `let`, or without a value.
    fn declaration(&self, i: usize) -> Vec<Fix> {
        let prev = &self.tokens[i - 1];
        match self.kind(i) {
            ";" => {
                let at = (0..i).rev().find(|&k| self.kind(k) == "let").map(|k| &self.tokens[k]);
                at.map(|t| auto("declare it with `var`", vec![replace(t.start, t.end, "var")])).into_iter().collect()
            }
            ":" => ["let", "var"].map(|w| review(format!("declare it with `{w}`"), vec![insert(prev.start, format!("{w} "))])).to_vec(),
            _ => {
                let ty = match prev.text.as_str() {
                    "int" => "i32",
                    "float" => "f32",
                    "double" => "f64",
                    "auto" => "",
                    t => t,
                };
                let ty = if ty.is_empty() { String::new() } else { format!(": {ty}") };
                let name = &self.tokens[i];
                ["let", "var"].map(|w| review(format!("declare it with `{w}`"), vec![replace(prev.start, name.end, format!("{w} {}{ty}", name.text))])).to_vec()
            }
        }
    }

    /// `f(match x { .. })` with the `match` in a variable before it. Only if nothing is calculated before the `match`.
    fn match_first(&self, i: usize) -> Option<Fix> {
        let start = (0..i).rev().find(|&k| matches!(self.kind(k), ";" | "{" | "}"))? + 1;
        let calls = (start..i).filter(|&k| self.kind(k) == "(").count();
        if calls != 1 || self.kind(i - 1) != "(" || !(start..i - 1).all(|k| matches!(self.kind(k), "IDENT" | "." | "self")) {
            return None;
        }
        let open = (i + 1..self.tokens.len()).find(|&k| self.kind(k) == "{")?;
        let close = self.matching(open)?;
        let free = |name: &str| !self.tokens.iter().any(|t| t.text == name);
        let name = ["value", "chosen", "result"].into_iter().find(|n| free(n))?;
        let (from, to) = (self.tokens[i].start, self.tokens[close].end);
        let first = insert(self.tokens[start].start, format!("let {name} = {}; ", &self.text[from..to]));
        Some(auto("give the value a name first", vec![first, replace(from, to, name)]))
    }

    /// `while let P = e { .. }` as a `loop` with a `match`.
    fn while_let(&self, i: usize) -> Option<Fix> {
        let (pattern, value, open) = self.let_condition(i)?;
        let close = self.matching(open)?;
        let head = format!("loop {{ match {value} {{ {pattern} => {{");
        let edits = vec![replace(self.tokens[i - 1].start, self.tokens[open].end, head), insert(self.tokens[close].end, " _ => break, } }")];
        Some(auto("write a `loop` with a `match`", edits))
    }

    /// The pattern and the value of `let P = e {`, and where the block opens.
    fn let_condition(&self, i: usize) -> Option<(String, &str, usize)> {
        let equals = (i..self.tokens.len().min(i + 60)).find(|&k| self.kind(k) == "=")?;
        let mut open = equals + 1;
        while self.kind(open) != "{" {
            open = if matches!(self.kind(open), "(" | "[") { self.matching(open)? } else { open } + 1;
            if matches!(self.kind(open), ";" | "}" | "EOF") {
                return None;
            }
        }
        let mut pattern = self.slice(i + 1, equals).to_string();
        for (theirs, ours) in [("Some(", "Option.some("), ("None", "Option.none"), ("Ok(", "Result.ok("), ("Err(", "Result.err(")] {
            if pattern.starts_with(theirs) {
                pattern = pattern.replacen(theirs, ours, 1);
            }
        }
        Some((pattern, self.slice(equals + 1, open), open))
    }

    /// `if let P = e { .. } else { .. }` as a `match`.
    fn if_let(&self, i: usize) -> Option<Fix> {
        if self.kind(i - 1) != "if" {
            return None;
        }
        let (pattern, value, open) = self.let_condition(i)?;
        let close = self.matching(open)?;
        let head = format!("match {value} {{ {pattern} => {{");
        let mut edits = vec![replace(self.tokens[i - 1].start, self.tokens[open].end, head)];
        match (self.kind(close + 1), self.kind(close + 2)) {
            ("else", "{") => {
                let last = self.matching(close + 2)?;
                edits.push(replace(self.tokens[close + 1].start, self.tokens[close + 1].end, "_ =>"));
                edits.push(insert(self.tokens[last].end, " }"));
            }
            ("else", _) => return None,
            _ => edits.push(insert(self.tokens[close].end, " _ => { } }")),
        }
        Some(auto("write a `match`", edits))
    }

    /// `for (i = a; i < b; i++)` as `for i in a..b`.
    fn counting_loop(&self, error: usize) -> Option<Fix> {
        let start = (0..error).rev().find(|&k| self.kind(k) == "for" && self.kind(k + 1) == "(")?;
        let close = self.matching(start + 1)?;
        let equals = (start + 2..close).find(|&k| self.kind(k) == "=")?;
        let name = &self.tokens[equals - 1].text;
        let parts: Vec<usize> = (equals..close).filter(|&k| self.kind(k) == ";").collect();
        let &[a, b] = parts.as_slice() else { return None };
        let same = |k: usize| self.tokens[k].text == *name;
        let range = match self.kind(a + 2) {
            "<" => "..",
            "<=" => "..=",
            _ => return None,
        };
        let step = self.text[self.tokens[b].end..self.tokens[close].start].replace([' ', '\n'], "");
        let by_one = [format!("{name}++"), format!("++{name}"), format!("{name}+=1"), format!("{name}={name}+1")].contains(&step);
        if !same(a + 1) || !by_one || equals + 1 >= a || a + 3 >= b {
            return None;
        }
        let new = format!("for {name} in {}{range}{}", self.slice(equals + 1, a), self.slice(a + 3, b));
        Some(review("loop over a range", vec![replace(self.tokens[start].start, self.tokens[close].end, new)]))
    }

    /// `x as T` as a conversion function.
    /// The operands and operators around token `i`.
    fn chain(&self, i: usize, logic: bool) -> Chain {
        const STOPS: &[&str] = &[
            ";", "{", "}", ",", "=", ":", "?", "=>", "return", "if", "while", "in", "orelse", "catch", "match", "EOF", "+=", "-=", "*=", "/=", "%=",
            "&=", "|=", "^=", "<<=", ">>=", "fail", "else",
        ];
        let stops = |k: usize| STOPS.contains(&self.kind(k)) || !logic && matches!(self.kind(k), "and" | "or" | "not");
        let mut first = i;
        while let Some(k) = first.checked_sub(1) {
            match self.kind(k) {
                ")" | "]" => match self.opening(k) {
                    Some(open) => first = open,
                    None => break,
                },
                "(" | "[" => break,
                _ if stops(k) => break,
                _ => first = k,
            }
        }
        let mut chain = Chain { operands: Vec::new(), ops: Vec::new() };
        let (mut start, mut k) = (first, first);
        loop {
            match self.kind(k) {
                "(" | "[" => match self.matching(k) {
                    Some(close) => k = close,
                    None => break,
                },
                ")" | "]" => break,
                _ if stops(k) => break,
                op if k > start && precedence(op, false) > 0 && OPERAND_END.contains(&self.kind(k - 1)) => {
                    chain.operands.push((start, k));
                    chain.ops.push(k);
                    start = k + 1;
                }
                _ => {}
            }
            k += 1;
        }
        chain.operands.push((start, k));
        chain
    }

    fn wrap(&self, (first, end): (usize, usize)) -> [Replacement; 2] {
        [insert(self.tokens[first].start, "("), insert(self.tokens[end - 1].end, ")")]
    }

    /// `a < b < c` as two comparisons.
    fn comparisons(&self, i: usize) -> Option<Fix> {
        let c = self.chain(i, false);
        let at: Vec<usize> = (0..c.ops.len()).filter(|&k| COMPARISON.contains(&self.kind(c.ops[k]))).collect();
        let mut edits = Vec::new();
        for w in at.windows(2) {
            let (first, end) = (c.operands[w[0] + 1].0, c.operands[w[1]].1);
            // The middle is written twice, so it must have no effects. Without a parenthesis, nothing is called.
            let plain = ["IDENT", "INT", "FLOAT", "CHAR", "BYTE", "self", ".", "+", "-", "*", "[", "]"];
            if !(first..end).all(|k| plain.contains(&self.kind(k))) {
                return None;
            }
            edits.push(insert(self.tokens[end - 1].end, format!(" and {}", self.slice(first, end))));
        }
        let (first, end) = (c.operands.first()?.0, c.operands.last()?.1);
        if first > 0 && matches!(self.kind(first - 1), "or" | "not") || self.kind(end) == "or" {
            let mut both = self.wrap((first, end)).into_iter();
            let (open, close) = (both.next()?, both.next()?);
            edits.insert(0, open);
            edits.push(close);
        }
        // `a == b == c` may also compare `a == b` with a `bool`.
        let ordered = at.iter().all(|&k| !matches!(self.kind(c.ops[k]), "==" | "!="));
        let grade = if ordered { Grade::Auto } else { Grade::Review };
        Some(Fix { title: "compare twice, joined by `and`".into(), grade, replace: edits })
    }

    /// `not a == b` as `not (a == b)`. For two values of type `bool`, the only case in which the
    /// other reading has a type, both mean the same.
    fn negated(&self, i: usize) -> Option<Fix> {
        let c = self.chain(i, false);
        let whole = (c.operands.first()?.0, c.operands.last()?.1);
        Some(auto("negate the comparison", self.wrap(whole).to_vec()))
    }

    /// `x is not p`, as Python writes it.
    fn is_not(&self, i: usize) -> Option<Fix> {
        let (first, last) = (self.chain(i - 1, false).operands.first()?.0, self.chain(i + 1, false).operands.last()?.1);
        let mut both = self.wrap((first, last)).into_iter();
        let (open, close) = (both.next()?, both.next()?);
        let (is, not) = (self.tokens.get(i - 1)?, self.tokens.get(i)?);
        Some(auto("negate the test", vec![replace(open.start, open.end, "not ("), replace(is.end, not.end, ""), close]))
    }

    /// Parentheses for operators that do not mix. Languages that agree leave one way; `bool` has no
    /// bitwise operators, so a comparison never is an operand of one.
    fn grouping(&self, i: usize) -> Vec<Fix> {
        let logic = matches!(self.kind(i), "and" | "or");
        let c = self.chain(i, logic);
        if c.ops.len() > 60 || c.operands.iter().any(|o| o.0 >= o.1) {
            return Vec::new();
        }
        let ops: Vec<&str> = c.ops.iter().map(|&k| self.kind(k)).collect();
        let edits = |go: bool| {
            let mut groups = Vec::new();
            group(&ops, 0, ops.len(), go, &mut groups);
            let mut out: Vec<Replacement> = groups.iter().flat_map(|&(a, b)| self.wrap((c.operands[a].0, c.operands[b].1))).collect();
            out.sort_by_key(|r| r.start);
            out
        };
        let (rust, go) = (edits(false), edits(true));
        if rust == go {
            return vec![auto("add the parentheses", rust)];
        }
        vec![review("group as C, Rust and Python do", rust), review("group as Go and Swift do", go)]
    }

    /// `if a { b } else { c }` as a value.
    fn conditional(&self, i: usize) -> Option<Fix> {
        let open = (i + 1..self.tokens.len()).find(|&k| matches!(self.kind(k), "{" | ";" | "EOF")).filter(|&k| self.kind(k) == "{")?;
        let close = self.matching(open)?;
        if self.kind(close + 1) != "else" || self.kind(close + 2) != "{" {
            return None;
        }
        let last = self.matching(close + 2)?;
        let single = |a: usize, b: usize| a + 1 < b && (a + 1..b).all(|k| !matches!(self.kind(k), ";" | "{" | "}"));
        if !single(open, close) || !single(close + 2, last) {
            return None;
        }
        let (a, b) = (self.slice(open + 1, close), self.slice(close + 3, last));
        let nested = |s: &str| if s.contains(" ? ") || s.contains("orelse") || s.contains("catch") { format!("({s})") } else { s.to_string() };
        let new = format!("{} ? {} : {}", nested(self.slice(i + 1, open)), nested(a), nested(b));
        Some(auto("write `condition ? a : b`", vec![replace(self.tokens[i].start, self.tokens[last].end, new)]))
    }

    /// `parse(x)?` as `try parse(x)`, and `a()?.b()` as `(try a()).b()`. The suffix is the token
    /// `dot`, or it goes on to `last` for `.await`.
    fn suffix_word(&self, dot: usize, last: usize, word: &str) -> Option<Fix> {
        let start = self.postfix_start(dot.checked_sub(1)?)?;
        let chained = matches!(self.kind(last + 1), "." | "(" | "[");
        let (open, close) = if chained { (format!("({word} "), ")") } else { (format!("{word} "), "") };
        Some(auto(format!("write `{word}` in front"), vec![insert(self.tokens[start].start, open), replace(self.tokens[dot].start, self.tokens[last].end, close)]))
    }

    /// `Point { x: 1, y }` as `Point(x: 1, y: y)`.
    fn construction(&self, i: usize) -> Option<Fix> {
        let close = self.matching(i)?;
        let start = self.tokens[i - 1].end;
        if close == i + 1 {
            return Some(auto("construct the value with `(..)`", vec![replace(start, self.tokens[close].end, "()")]));
        }
        if self.kind(i + 1) != "IDENT" || !matches!(self.kind(i + 2), ":" | "," | "}") {
            return None;
        }
        let mut edits = vec![replace(start, self.tokens[i + 1].start, "(")];
        let mut k = i + 1;
        while k < close {
            let first = matches!(self.kind(k - 1), "{" | ",");
            if first && self.kind(k) == ".." {
                return None; // `..base` has no counterpart
            }
            if first && self.kind(k) == "IDENT" && matches!(self.kind(k + 1), "," | "}") {
                edits.push(insert(self.tokens[k].end, format!(": {}", self.tokens[k].text)));
            }
            k = if matches!(self.kind(k), "(" | "[" | "{") { self.matching(k)? } else { k } + 1;
        }
        let end = if self.kind(close - 1) == "," { self.tokens[close - 1].start } else { self.tokens[close - 1].end };
        edits.push(replace(end, self.tokens[close].end, ")"));
        Some(auto("construct the value with `(..)`", edits))
    }

    /// `&[T]` as `Span[T]`, and `&mut [T]` as `SpanMut[T]`.
    fn view(&self, i: usize) -> Option<Fix> {
        let open = self.opening(i)?;
        let (from, name) = match (self.kind(open.checked_sub(1)?), open.checked_sub(2).map(|k| self.kind(k))) {
            ("&", _) => (open - 1, "Span"),
            ("mut", Some("&")) => (open - 2, "SpanMut"),
            _ => return None,
        };
        Some(auto(format!("write `{name}[..]`"), vec![replace(self.tokens[from].start, self.tokens[open].start, name)]))
    }

    /// `Vec<Vec<u8>>` as `Vec[Vec[u8]]`, from the `<` at `i`.
    fn angle_brackets(&self, i: usize) -> Option<Fix> {
        let mut out = Vec::new();
        let mut depth = 0;
        for t in self.tokens[i..].iter().take(60) {
            let new = match t.kind_name() {
                "<" => "[",
                ">" => "]",
                ">>" => "]]",
                ";" | "{" | "}" | "EOF" => return None,
                _ => continue,
            };
            depth += if new == "[" { 1 } else { -(new.len() as i32) };
            out.push(replace(t.start, t.end, new));
            if depth <= 0 {
                return (depth == 0).then(|| auto("write the arguments in brackets", out));
            }
        }
        None
    }

    // ---- the search ----

    /// Repairs of one token at an error, the likeliest first. They still have to be verified.
    fn search(&self, e: &SyntaxError, region: &Region) -> Vec<Fix> {
        let i = e.token;
        let tok = &self.tokens[i];
        let mut out = self.braces(region.first, i);
        if region.list == List::Statements {
            // The next statement can look like the rest of this one: `x` and then `*a = 1;`.
            let column = self.tokens[region.first].col;
            let next = (region.first + 1..=i).find(|&k| self.fresh(k) && self.tokens[k].col == column && self.kind(k - 1) != "}");
            out.extend(next.map(|k| review("insert `;`", vec![insert(self.tokens[k - 1].end, ";")])));
        }
        if self.tokens[region.first..region.end.max(region.first)].iter().any(|t| t.kind == INVALID) {
            return out;
        }
        let previous = i.checked_sub(1).map(|k| &self.tokens[k]);
        let structure = |s: &str| STRUCTURE.contains(&s);
        let wanted: Vec<&str> = e.expected.iter().map(|&t| term_name(t)).filter(|n| structure(n)).collect();
        let put = |s: &str| match previous.filter(|_| CLOSERS.contains(&s) || matches!(s, "(" | "[" | "." | ":")) {
            // Separators and closing brackets belong to what is before them.
            Some(p) => review(format!("insert `{s}`"), vec![insert(p.end, if s == ":" { ": " } else { s })]),
            None => review(format!("insert `{s}`"), vec![insert(tok.start, format!("{s} "))]),
        };
        let (closers, others): (Vec<&str>, Vec<&str>) = wanted.iter().partition(|s| CLOSERS.contains(s));
        // The order was chosen by measuring (TD-052).
        let new_line = previous.is_none_or(|p| p.line < tok.line);
        let swap = |s: &&str| review(format!("replace `{}` with `{s}`", tok.text), vec![replace(tok.start, tok.end, *s)]);
        // A keyword is never removed for the sake of the grammar: `unsafe` and `mut` mean something.
        let drop = |t: &Token| review(format!("remove `{}`", t.text), vec![replace(t.start, t.end, "")]);
        let droppable = |t: &Token| structure(t.kind_name()) || t.kind_name() == "IDENT";
        let present = tok.kind != EOF;
        if let Some(p) = previous.filter(|p| p.text == tok.text) {
            out.push(drop(p));
        }
        let next = self.tokens.get(i + 1).filter(|t| present && t.kind != EOF);
        if tok.kind_name() == "mut" && e.expected.iter().any(|&t| term_name(t) == "&") {
            out.push(review("write `&mut`", vec![insert(tok.start, "&")]));
        }
        if present && !new_line && structure(tok.kind_name()) {
            out.extend(wanted.iter().map(swap));
        }
        out.extend(closers.iter().map(|s| put(s)));
        out.extend(others.iter().map(|s| put(s)));
        if present && droppable(tok) {
            out.push(drop(tok));
        }
        if present && new_line && structure(tok.kind_name()) {
            out.extend(wanted.iter().map(swap));
        }
        out.extend(previous.filter(|p| droppable(p)).map(drop));
        // Keywords, in front of the error or of the statement: `in` and `{` come late.
        let word = |s: &str, t: &Token| review(format!("insert `{s}`"), vec![insert(t.start, format!("{s} "))]);
        let words = e.expected.iter().map(|&t| term_name(t)).filter(|n| WORDS.contains(n));
        out.extend(words.map(|s| word(s, tok)));
        if region.list == List::Statements && region.first < i {
            let late: &[&str] = match tok.kind_name() {
                "in" => &["for"],
                "{" => &["if", "while", "match", "unsafe"],
                _ => &[],
            };
            out.extend(late.iter().map(|s| word(s, &self.tokens[region.first])));
        }
        // Two neighbours in the wrong order.
        let exchange = |a: &Token, b: &Token| {
            let movable = [a, b].iter().all(|t| droppable(t) || !t.text.starts_with(|c: char| c.is_ascii_lowercase()));
            movable.then(|| review(format!("exchange `{}` and `{}`", a.text, b.text), vec![replace(a.start, a.end, b.text.clone()), replace(b.start, b.end, a.text.clone())]))
        };
        out.extend(previous.filter(|_| present).and_then(|p| exchange(p, tok)));
        out.extend(next.and_then(|n| exchange(tok, n)));
        out.extend(i.checked_sub(2).and_then(|k| exchange(&self.tokens[k], &self.tokens[k + 1])));
        out
    }

    /// The brace that indentation asks for: a block that is not closed where its lines end, or
    /// that is closed too early.
    fn braces(&self, first: usize, error: usize) -> Vec<Fix> {
        let fresh = |k: usize| self.fresh(k);
        let margin = |k: usize| self.margin(k);
        let line = |k: usize| self.tokens[k].line;
        // The search looks a little further back when the error is between items.
        let from = if first > 0 && self.kind(first - 1) == "}" { self.opening(first - 1).unwrap_or(first) } else { first };
        let mut open: Vec<usize> = Vec::new();
        for k in from..=error.min(self.tokens.len() - 1) {
            let closes = self.kind(k) == "}";
            if let Some(&top) = open.last().filter(|&&t| fresh(k) && line(t) < line(k)) {
                let (inner, here) = (margin(top), self.tokens[k].col);
                if here < inner || here == inner && !closes {
                    let at = self.tokens[k - 1].end;
                    let brace = format!("\n{}}}", " ".repeat(inner as usize - 1));
                    return vec![review(format!("close the `{{` of line {}", line(top)), vec![insert(at, brace)])];
                }
                if closes && here > inner {
                    let t = &self.tokens[k];
                    return vec![review(format!("remove the `}}` of line {}", t.line), vec![replace(t.start, t.end, "")])];
                }
            }
            match self.kind(k) {
                "{" => open.push(k),
                "}" => _ = open.pop(),
                _ => {}
            }
        }
        Vec::new()
    }
}

/// The tokens that give a program its structure. Only these are inserted: an operator or a name
/// would parse in many places and mean something new in each.
const STRUCTURE: &[&str] = &[";", ",", ")", "]", "}", "(", "[", "{", ":", "=", "=>", "->", ".", "in", "fn"];
const CLOSERS: &[&str] = &[";", ",", ")", "]", "}"];
/// Keywords that may be missing.
const WORDS: &[&str] = &[
    "use", "struct", "enum", "impl", "trait", "const", "static", "type", "fails", "effects", "effect", "safety", "self", "return", "let", "if",
    "match", "for",
];

/// How tightly an operator binds: as in C, Rust and Python, or as in Go and Swift. Bitwise
/// operators bind tighter than comparisons in all of them but C, where that reading has no type.
fn precedence(op: &str, go: bool) -> u8 {
    match op {
        "*" | "/" | "%" => 9,
        "+" | "-" => 8,
        "<<" | ">>" => if go { 9 } else { 7 },
        "&" => if go { 9 } else { 6 },
        "^" => if go { 8 } else { 5 },
        "|" => if go { 8 } else { 4 },
        ".." | "..=" => 2,
        "and" => 1,
        "or" => 0,
        _ if COMPARISON.contains(&op) => 3,
        _ => return 0,
    }
    .max((op == "or") as u8)
}

/// Finds the operands `a..=b` that need parentheses, in the tree of the operators `lo..hi`.
fn group(ops: &[&str], lo: usize, hi: usize, go: bool, out: &mut Vec<(usize, usize)>) {
    let bind = |k: usize| if ops[k] == "or" { 0 } else { precedence(ops[k], go) };
    // Operators of one level group to the left, so the last of the loosest is the root.
    let Some(root) = (lo..hi).rev().min_by_key(|&k| bind(k)) else { return };
    for (a, b, right) in [(lo, root, false), (root + 1, hi, true)] {
        let Some(child) = (a..b).rev().min_by_key(|&k| bind(k)) else { continue };
        if !mixes(ops[root], ops[child], right) {
            out.push((a, b));
        }
        group(ops, a, b, go, out);
    }
}

/// Whether an operand of `parent` may be an operation of `child` without parentheses (SYN-26).
fn mixes(parent: &str, child: &str, right: bool) -> bool {
    let arithmetic = |op: &str| matches!(op, "+" | "-" | "*" | "/" | "%");
    match parent {
        "and" | "or" => child != "and" && child != "or" || child == parent && !right,
        "&" | "|" | "^" => child == parent && !right,
        "<<" | ">>" => false,
        _ => arithmetic(child),
    }
}

/// Applies the fixes graded `auto` until none is left, and returns the text with the titles and
/// lines of the fixes. Line endings are changed to LF first (LEX-2).
pub fn repair(module: &str, text: &str) -> (String, Vec<(usize, String)>) {
    let mut text = text.to_string();
    let mut done = Vec::new();
    if text.contains("\r\n") {
        text = text.replace("\r\n", "\n");
        done.push((1, "end lines with LF".to_string()));
    }
    // A fix may uncover more errors.
    for _ in 0..100 {
        let checked = crate::check::check(module, &text);
        let (next, applied) = round(&text, &checked.diagnostics);
        if applied.is_empty() {
            break;
        }
        done.extend(applied.into_iter().map(|a| (a.line, a.title)));
        text = next;
    }
    (text, done)
}

/// A fix that has been applied: which problem it is for, by number, and what it does where.
pub struct Applied {
    pub problem: usize,
    pub line: usize,
    pub title: String,
}

/// Applies the first fix of each problem that is graded `auto` and does not touch one before it.
pub fn round(text: &str, problems: &[Diagnostic]) -> (String, Vec<Applied>) {
    let certain = |(i, d): (usize, &'_ Diagnostic)| d.fixes.first().filter(|f| f.grade == Grade::Auto).map(|_| i);
    let mut order: Vec<usize> = problems.iter().enumerate().filter_map(certain).collect();
    let start = |i: usize| problems[i].fixes[0].replace.first().map_or(0, |r| r.start);
    order.sort_by_key(|i| start(*i));
    let lines = Lines::new(text);
    let mut edits: Vec<Replacement> = Vec::new();
    let mut done = Vec::new();
    for i in order {
        if edits.iter().all(|e| e.end < start(i)) {
            let f = &problems[i].fixes[0];
            done.push(Applied { problem: i, line: lines.position(start(i)).0, title: f.title.clone() });
            edits.extend(f.replace.iter().cloned());
        }
    }
    (auto("", edits).apply(text), done)
}
