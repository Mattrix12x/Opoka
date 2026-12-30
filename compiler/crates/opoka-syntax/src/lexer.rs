//! The lexer (specification chapter 02). It is a port of `Lexer` in
//! `specification/tools/opspec.py`, the reference lexer, and must produce the same tokens and the
//! same error messages for every input; `tests/conformance.rs` checks this on every example.
//! Positions are 1-based lines and columns counted in Unicode scalar values, as in the reference.
//!
//! Unlike the reference, this lexer records comments, which OP-Tree keeps (REP-3), and does not
//! stop at the first error: `lex_all` puts an `INVALID` token where a token cannot be read and goes
//! on, so that an error costs one item and not the whole module.

use crate::generated::{KEYWORDS, PUNCTUATION, TERMINALS};
use std::fmt;

/// A terminal id: an index into `generated::TERMINALS`, or `INVALID`.
pub type TermId = u16;

/// The kind of a token that could not be read. No grammar rule accepts it.
pub const INVALID: TermId = u16::MAX;

/// The name of a terminal in the grammar.
pub fn term_name(t: TermId) -> &'static str {
    TERMINALS.get(t as usize).copied().unwrap_or("INVALID")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: TermId,
    pub text: String,
    /// Byte offsets into the source.
    pub start: usize,
    pub end: usize,
    pub line: u32,
    pub col: u32,
}

impl Token {
    pub fn kind_name(&self) -> &'static str {
        term_name(self.kind)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comment {
    /// The comment's text, from `//` to the end of the line.
    pub text: String,
    pub start: usize,
    pub end: usize,
    pub line: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LexError {
    pub line: u32,
    pub col: u32,
    /// The bytes at fault.
    pub offset: usize,
    pub end: usize,
    /// The rule that is broken.
    pub rule: &'static str,
    pub message: String,
}

impl fmt::Display for LexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: lexical error: {}", self.line, self.col, self.message)
    }
}

impl std::error::Error for LexError {}

#[derive(Debug, Default)]
pub struct Lexed {
    /// The tokens, ending with `EOF`.
    pub tokens: Vec<Token>,
    pub comments: Vec<Comment>,
}

/// Spellings from other languages that Opoka rejects at the lexical level (LEX-18), with the fix.
pub const FOREIGN: &[(&str, &str)] = &[
    ("&&", "Opoka writes logical and as `and`"),
    ("||", "Opoka writes logical or as `or`"),
    ("::", "Opoka paths use `.`, as in `core.mem.Span`"),
    ("!", "Opoka writes negation as `not` and has no macros (`name!`)"),
    ("#", "Opoka attributes are written `@name`, and comments `// text`"),
    ("$", "`$` is not used in Opoka"),
    ("/*", "Opoka has only line comments (`//`); to divide by a dereference write `a / *p`"),
    ("++", "Opoka has no increment operator; write `x += 1`"),
    ("--", "Opoka has no decrement operator; write `x -= 1` (and `a - -b` for a negated operand)"),
];

pub fn term_id(name: &str) -> TermId {
    TERMINALS.binary_search(&name).unwrap_or_else(|_| panic!("no terminal {name:?}")) as TermId
}

/// Characters that comments and literals must not contain (LEX-21).
pub fn is_hidden(c: char) -> bool {
    matches!(c as u32, 0x00..=0x08 | 0x0b..=0x1f | 0x7f..=0x9f | 0x061c | 0x200e | 0x200f
        | 0x202a..=0x202e | 0x2066..=0x2069)
}

/// `repr()` of a short string, as Python prints it in the reference lexer's messages.
pub fn py_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::new();
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || (0x7f..=0xa0).contains(&(c as u32)) => {
                out.push_str(&format!("\\x{:02x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

struct Lexer<'a> {
    text: &'a str,
    bytes: &'a [u8],
    line_starts: Vec<usize>,
    symbols: Vec<&'static str>,
    out: Lexed,
    errors: Vec<LexError>,
    ids: Ids,
    /// The position of the last token, from which the next one is counted: offset, line, column.
    last: (usize, u32, u32),
    /// Whether a carriage return has been reported. A file with one usually has one in every line.
    carriage_return: bool,
}

struct Ids {
    ident: TermId,
    int: TermId,
    float: TermId,
    chr: TermId,
    byte: TermId,
    string: TermId,
    bytes: TermId,
    cstring: TermId,
    fs_start: TermId,
    fs_text: TermId,
    fs_open: TermId,
    fs_spec: TermId,
    fs_close: TermId,
    fs_end: TermId,
    eof: TermId,
    dot: TermId,
}

/// Lexes a whole source file, up to the first error.
pub fn lex(text: &str) -> Result<Lexed, LexError> {
    let (lexed, errors) = lex_all(text);
    match errors.into_iter().next() {
        Some(e) => Err(e),
        None => Ok(lexed),
    }
}

/// Lexes a whole source file. The errors come in the order in which the text is read.
pub fn lex_all(text: &str) -> (Lexed, Vec<LexError>) {
    let mut symbols: Vec<&'static str> = PUNCTUATION.iter().copied().chain(FOREIGN.iter().map(|f| f.0)).collect();
    symbols.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
    let mut line_starts = vec![0];
    line_starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
    let ids = Ids {
        ident: term_id("IDENT"),
        int: term_id("INT"),
        float: term_id("FLOAT"),
        chr: term_id("CHAR"),
        byte: term_id("BYTE"),
        string: term_id("STRING"),
        bytes: term_id("BYTESTRING"),
        cstring: term_id("CSTRING"),
        fs_start: term_id("FSTRING_START"),
        fs_text: term_id("FSTRING_TEXT"),
        fs_open: term_id("FSTRING_OPEN"),
        fs_spec: term_id("FSTRING_SPEC"),
        fs_close: term_id("FSTRING_CLOSE"),
        fs_end: term_id("FSTRING_END"),
        eof: term_id("EOF"),
        dot: term_id("."),
    };
    let mut lx = Lexer {
        text,
        bytes: text.as_bytes(),
        line_starts,
        symbols,
        out: Lexed::default(),
        errors: Vec::new(),
        ids,
        last: (0, 1, 1),
        carriage_return: false,
    };
    let mut i = 0;
    while i < text.len() {
        let (tokens, last) = (lx.out.tokens.len(), lx.last);
        match lx.step(i, false) {
            Ok(next) => i = next,
            Err(mut e) => {
                // Drop what was read of an f-string before its error.
                lx.out.tokens.truncate(tokens);
                lx.last = last;
                let end = lx.resume(i);
                if e.offset == i {
                    e.end = end;
                }
                lx.errors.push(e);
                lx.add(INVALID, text[i..end].to_string(), i, end);
                i = end;
            }
        }
    }
    let eof = lx.ids.eof;
    lx.add(eof, String::new(), text.len(), text.len());
    (lx.out, lx.errors)
}

impl<'a> Lexer<'a> {
    /// The line and column of any offset, for errors and comments.
    fn pos(&self, i: usize) -> (u32, u32) {
        let line = self.line_starts.partition_point(|&s| s <= i) - 1;
        let col = self.text[self.line_starts[line]..i].chars().count() + 1;
        (line as u32 + 1, col as u32)
    }

    fn error(&self, i: usize, rule: &'static str, message: impl Into<String>) -> LexError {
        let (line, col) = self.pos(i);
        let end = i + self.at(i).map_or(0, char::len_utf8);
        LexError { line, col, offset: i, end, rule, message: message.into() }
    }

    fn err<T>(&self, i: usize, rule: &'static str, message: impl Into<String>) -> Result<T, LexError> {
        Err(self.error(i, rule, message))
    }

    /// Where lexing goes on after an error in the token that starts at `i`.
    fn resume(&self, i: usize) -> usize {
        let rest = &self.text[i..];
        let run = |ok: fn(char) -> bool| rest.find(|c| !ok(c)).unwrap_or(rest.len());
        let line = run(|c| c != '\n');
        let first = rest.chars().next().unwrap();
        let word: fn(char) -> bool = |c| c.is_alphanumeric() || c == '_' || c as u32 > 0x7f;
        i + if first == '"' || ["f\"", "b\"", "c\""].iter().any(|p| rest.starts_with(p)) {
            line // an unterminated literal takes the rest of its line
        } else if first == '\'' || rest.starts_with("b'") {
            // `'ab'` up to its closing quote, `'a` up to the end of the name.
            let open = if first == 'b' { 2 } else { 1 };
            rest[open..line].find('\'').map_or_else(|| open + rest[open..].find(|c| !word(c)).unwrap_or(rest.len() - open), |k| k + open + 1)
        } else if let Some((symbol, _)) = FOREIGN.iter().filter(|f| rest.starts_with(f.0)).max_by_key(|f| f.0.len()) {
            symbol.len()
        } else if word(first) {
            run(word)
        } else {
            first.len_utf8()
        }
    }

    /// Reports a hidden character. The text is kept, so the error does not cost its item.
    fn check_text(&mut self, text: &str, at: usize) {
        if let Some((k, c)) = text.char_indices().find(|&(_, c)| is_hidden(c)) {
            let message = format!(
                "invisible or bidirectional control character U+{:04X}; write it as an escape (\\u{{{:x}}}) in a literal, or remove it",
                c as u32, c as u32
            );
            self.errors.push(self.error(at + k, "LEX-21", message));
        }
    }

    /// Whether a word of the keyword table is an ordinary name here (LEX-9).
    fn is_name(&self, word: &str, end: usize) -> bool {
        // After `.` and `fn` there is always a name.
        let named = self.out.tokens.last().is_some_and(|t| t.text == "." || t.text == "fn");
        let rest = self.text[end..].trim_start_matches([' ', '\t', '\n']);
        let next = &rest[..rest.bytes().take_while(|b| b.is_ascii_alphanumeric() || *b == b'_').count()];
        let joined = matches!(next, "and" | "or" | "orelse" | "catch" | "in" | "is");
        match word {
            "union" | "var" | "is" => named,
            "label" => named || next.is_empty() || KEYWORDS.binary_search(&next).is_ok(),
            "effects" | "fails" | "safety" | "requires" | "ensures" | "internal" | "linear" => {
                // An expression after `requires` and `ensures` can start with these.
                let starts = matches!(word, "requires" | "ensures") && rest.starts_with(['-', '*', '&']);
                named || joined || !starts && rest.starts_with([':', '=', ';', ',', '.', ')', ']', '{', '}', '<', '>', '+', '-', '*', '&', '/', '%', '?', '|', '^'])
            }
            _ => false,
        }
    }

    fn add(&mut self, kind: TermId, text: String, start: usize, end: usize) {
        if kind == self.ids.chr || kind == self.ids.string || kind == self.ids.cstring || kind == self.ids.fs_text {
            self.check_text(&text, start);
        }
        // Tokens come in order, so counting on from the last one takes linear time in all.
        let (from, mut line, mut col) = self.last;
        for c in self.text[from..start].chars() {
            (line, col) = if c == '\n' { (line + 1, 1) } else { (line, col + 1) };
        }
        self.last = (start, line, col);
        self.out.tokens.push(Token { kind, text, start, end, line, col });
    }

    fn at(&self, i: usize) -> Option<char> {
        self.text[i..].chars().next()
    }

    fn step(&mut self, i: usize, in_interp: bool) -> Result<usize, LexError> {
        let t = self.text;
        let ch = self.at(i).unwrap();
        if ch == '\n' {
            if in_interp {
                return self.err(i, "LEX-17", "line break inside an f-string interpolation");
            }
            return Ok(i + 1);
        }
        if ch == '\r' {
            // Reported once, and otherwise read as white space.
            if !std::mem::replace(&mut self.carriage_return, true) {
                self.errors.push(self.error(i, "LEX-2", "carriage return; Opoka source uses LF line endings"));
            }
            return Ok(i + 1);
        }
        if ch as u32 > 0x7f {
            let byte_order_mark = i == 0 && ch == '\u{feff}';
            let e = self.error(
                i,
                if byte_order_mark { "LEX-1" } else { "LEX-3" },
                format!("non-ASCII character U+{:04X}; outside comments and string or character literals Opoka source is ASCII", ch as u32),
            );
            if byte_order_mark {
                self.errors.push(e);
                return Ok(ch.len_utf8());
            }
            return Err(e);
        }
        if ch == ' ' || ch == '\t' {
            let n = self.bytes[i..].iter().take_while(|&&b| b == b' ' || b == b'\t').count();
            return Ok(i + n);
        }
        if !in_interp && t[i..].starts_with("//") {
            let end = t[i..].find('\n').map_or(t.len(), |k| i + k);
            self.check_text(&t[i..end], i);
            let (line, _) = self.pos(i);
            self.out.comments.push(Comment { text: t[i..end].to_string(), start: i, end, line });
            return Ok(end);
        }
        if ch == '"' || ch == '\'' || ["f\"", "b\"", "b'", "c\""].iter().any(|p| t[i..].starts_with(p)) {
            if in_interp && t[i..].starts_with("f\"") {
                return self.err(i, "LEX-17", "an f-string has no other f-string inside an interpolation");
            }
            return self.literal(i);
        }
        if ch.is_ascii_alphabetic() || ch == '_' {
            let n = self.bytes[i..].iter().take_while(|b| b.is_ascii_alphanumeric() || **b == b'_').count();
            let word = &t[i..i + n];
            let kind = if KEYWORDS.binary_search(&word).is_ok() && !self.is_name(word, i + n) { term_id(word) } else { self.ids.ident };
            self.add(kind, word.to_string(), i, i + n);
            return Ok(i + n);
        }
        if ch.is_ascii_digit() {
            let after_dot = self.out.tokens.last().is_some_and(|tk| tk.kind == self.ids.dot);
            let float = if after_dot { None } else { match_float(self.bytes, i) };
            let (kind, end) = match float {
                Some(end) => (self.ids.float, end),
                None => (self.ids.int, match_int(self.bytes, i)),
            };
            if let Some(next) = self.at(end)
                && (next.is_alphanumeric() || next == '_') {
                    let slice = &t[i..end + next.len_utf8()];
                    return self.err(
                        i,
                        "LEX-12",
                        format!("invalid numeric literal {}; suffixes are written `_u8`, `_i64`, `_f32`", py_repr(slice)),
                    );
                }
            self.add(kind, t[i..end].to_string(), i, end);
            return Ok(end);
        }
        for k in 0..self.symbols.len() {
            let sym = self.symbols[k];
            if t[i..].starts_with(sym) {
                if let Some((_, why)) = FOREIGN.iter().find(|f| f.0 == sym) {
                    return self.err(i, "LEX-18", format!("unexpected '{sym}': {why}"));
                }
                self.add(term_id(sym), sym.to_string(), i, i + sym.len());
                return Ok(i + sym.len());
            }
        }
        self.err(i, "LEX-19", format!("unexpected character {}", py_repr(&ch.to_string())))
    }

    fn literal(&mut self, i: usize) -> Result<usize, LexError> {
        let t = self.text;
        if t[i..].starts_with("f\"") {
            return self.fstring(i);
        }
        if t[i..].starts_with("b\"") {
            return match match_bytes(t, i) {
                Some(end) => {
                    let id = self.ids.bytes;
                    self.add(id, t[i..end].to_string(), i, end);
                    Ok(end)
                }
                None => self.err(i, "LEX-16", "malformed byte string (printable ASCII and escapes only)"),
            };
        }
        if t[i..].starts_with("c\"") {
            return match match_string(t, i + 1) {
                Some(end) if has_zero(&t[i + 2..end - 1]) => {
                    // The text is kept, so the error does not cost its item.
                    self.errors.push(self.error(i, "LEX-22", "a C string ends at its first zero, so there is none in it; the one at its end is added"));
                    let id = self.ids.cstring;
                    self.add(id, t[i..end].to_string(), i, end);
                    Ok(end)
                }
                Some(end) => {
                    let id = self.ids.cstring;
                    self.add(id, t[i..end].to_string(), i, end);
                    Ok(end)
                }
                None => self.err(i, "LEX-22", "unterminated or malformed C string"),
            };
        }
        if t[i..].starts_with("b'") {
            return match match_byte(t, i) {
                Some(end) => {
                    let id = self.ids.byte;
                    self.add(id, t[i..end].to_string(), i, end);
                    Ok(end)
                }
                None => self.err(
                    i,
                    "LEX-16",
                    "a byte literal holds one printable ASCII character or an escape, as in `b'a'`; a byte string is written `b\"..\"`",
                ),
            };
        }
        if t[i..].starts_with('\'') {
            if let Some(end) = match_char(t, i) {
                let id = self.ids.chr;
                self.add(id, t[i..end].to_string(), i, end);
                return Ok(end);
            }
            if match_quoted(t, i).is_some() {
                return self.err(i, "LEX-13", "a character literal holds one character; a string is written in double quotes");
            }
            let next = self.bytes.get(i + 1).copied().unwrap_or(0);
            if next.is_ascii_alphabetic() || next == b'_' {
                return self.err(i, "LEX-13", "Opoka has no lifetime parameters; name the dependency instead, as in `-> &T in items`");
            }
            return self.err(i, "LEX-13", "malformed character literal");
        }
        match match_string(t, i) {
            Some(end) => {
                let id = self.ids.string;
                self.add(id, t[i..end].to_string(), i, end);
                Ok(end)
            }
            None => self.err(i, "LEX-15", "unterminated or malformed string literal"),
        }
    }

    fn fstring(&mut self, i: usize) -> Result<usize, LexError> {
        let t = self.text;
        let id = self.ids.fs_start;
        self.add(id, "f\"".into(), i, i + 2);
        let (mut j, mut text_start) = (i + 2, i + 2);
        loop {
            let Some(c) = self.at(j).filter(|&c| c != '\n') else {
                return self.err(i, "LEX-17", "unterminated f-string");
            };
            if c == '"' {
                self.flush(text_start, j);
                let id = self.ids.fs_end;
                self.add(id, "\"".into(), j, j + 1);
                return Ok(j + 1);
            }
            if c == '\\' {
                match match_escape(t, j, true) {
                    Some(end) => j = end,
                    None => return self.err(j, "LEX-14", "invalid escape in f-string"),
                }
            } else if t[j..].starts_with("{{") || t[j..].starts_with("}}") {
                j += 2;
            } else if c == '}' {
                return self.err(j, "LEX-17", "a single '}' in an f-string must be written '}}'");
            } else if c == '{' {
                self.flush(text_start, j);
                let id = self.ids.fs_open;
                self.add(id, "{".into(), j, j + 1);
                j = self.interpolation(j + 1)?;
                text_start = j;
            } else {
                j += c.len_utf8();
            }
        }
    }

    fn flush(&mut self, start: usize, end: usize) {
        if end > start {
            let id = self.ids.fs_text;
            self.add(id, self.text[start..end].to_string(), start, end);
        }
    }

    fn interpolation(&mut self, mut j: usize) -> Result<usize, LexError> {
        let t = self.text;
        let mut depth: i32 = 0;
        // Each `?` has a `:` of its own, which is not the one before a format.
        let mut open = 0;
        loop {
            let Some(c) = self.at(j) else {
                return self.err(j, "LEX-17", "unterminated f-string interpolation");
            };
            if c == '}' && depth == 0 {
                let id = self.ids.fs_close;
                self.add(id, "}".into(), j, j + 1);
                return Ok(j + 1);
            }
            if c == ':' && depth == 0 && open == 0 {
                let end = j + t[j..].find(['}', '"', '\n']).unwrap_or(t.len() - j);
                let id = self.ids.fs_spec;
                self.add(id, t[j..end].to_string(), j, end);
                j = end;
                if !t[j..].starts_with('}') {
                    return self.err(j, "LEX-17", "format specification must end with '}'");
                }
                continue;
            }
            if c == '{' || c == '}' {
                return self.err(j, "LEX-17", "braces are not allowed inside an f-string interpolation");
            }
            match c {
                '(' | '[' => depth += 1,
                ')' | ']' => depth -= 1,
                '?' if depth == 0 => open += 1,
                ':' if depth == 0 => open -= 1,
                _ => {}
            }
            j = self.step(j, true)?;
        }
    }
}

// ---- matchers for the reference lexer's regular expressions; each returns the end offset ----

fn digits(b: &[u8], mut i: usize, ok: impl Fn(u8) -> bool) -> Option<usize> {
    // ok(?:_?ok)*  -- at least one digit, single underscores only between digits
    if !b.get(i).is_some_and(|&c| ok(c)) {
        return None;
    }
    i += 1;
    loop {
        if b.get(i).is_some_and(|&c| ok(c)) {
            i += 1;
        } else if b.get(i) == Some(&b'_') && b.get(i + 1).is_some_and(|&c| ok(c)) {
            i += 2;
        } else {
            return Some(i);
        }
    }
}

/// `[0-9](?:_?[0-9])*\.[0-9](?:_?[0-9])*(?:[eE][+-]?[0-9]+)?(?:_f(?:32|64))?`
fn match_float(b: &[u8], i: usize) -> Option<usize> {
    let dec = |c: u8| c.is_ascii_digit();
    let mut j = digits(b, i, dec)?;
    if b.get(j) != Some(&b'.') {
        return None;
    }
    j = digits(b, j + 1, dec)?;
    if matches!(b.get(j), Some(b'e' | b'E')) {
        let mut k = j + 1;
        if matches!(b.get(k), Some(b'+' | b'-')) {
            k += 1;
        }
        let n = b[k.min(b.len())..].iter().take_while(|c| c.is_ascii_digit()).count();
        if n > 0 {
            j = k + n;
        }
    }
    if b[j..].starts_with(b"_f32") || b[j..].starts_with(b"_f64") {
        j += 4;
    }
    Some(j)
}

/// `(?:0x..|0o..|0b..|[0-9](?:_?[0-9])*)(?:_[iu](?:size|[0-9]+))?`
fn match_int(b: &[u8], i: usize) -> usize {
    type Radix = (&'static [u8], fn(u8) -> bool);
    let radix: [Radix; 3] =
        [(b"0x", |c| c.is_ascii_hexdigit()), (b"0o", |c| (b'0'..=b'7').contains(&c)), (b"0b", |c| c == b'0' || c == b'1')];
    let mut end = None;
    for (prefix, ok) in radix {
        if b[i..].starts_with(prefix)
            && let Some(e) = digits(b, i + 2, ok) {
                end = Some(e);
                break;
            }
    }
    let mut j = end.unwrap_or_else(|| digits(b, i, |c| c.is_ascii_digit()).unwrap());
    if b.get(j) == Some(&b'_') && matches!(b.get(j + 1), Some(b'i' | b'u')) {
        let k = j + 2;
        if b[k..].starts_with(b"size") {
            j = k + 4;
        } else {
            let n = b[k..].iter().take_while(|c| c.is_ascii_digit()).count();
            if n > 0 {
                j = k + n;
            }
        }
    }
    j
}

/// One escape at `j` (which holds `\`): `\\(?:[nrt0\\'"]|x[0-9a-fA-F]{2}|u\{[0-9a-fA-F]{1,6}\})`.
/// Byte strings do not allow the `\u{...}` form.
fn match_escape(t: &str, j: usize, unicode: bool) -> Option<usize> {
    let b = t.as_bytes();
    match b.get(j + 1)? {
        b'n' | b'r' | b't' | b'0' | b'\\' | b'\'' | b'"' => Some(j + 2),
        b'x' if b.get(j + 2).is_some_and(u8::is_ascii_hexdigit) && b.get(j + 3).is_some_and(u8::is_ascii_hexdigit) => Some(j + 4),
        b'u' if unicode && b.get(j + 2) == Some(&b'{') => {
            let n = b[j + 3..].iter().take_while(|c| c.is_ascii_hexdigit()).count();
            ((1..=6).contains(&n) && b.get(j + 3 + n) == Some(&b'}')).then_some(j + 4 + n)
        }
        _ => None,
    }
}

/// The end of a string in single quotes, which no use of a lifetime looks like.
pub fn match_quoted(t: &str, i: usize) -> Option<usize> {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let rest = t[i..].strip_prefix('\'')?;
    let inner = &rest[..rest.find(|c: char| !(word(c) || " .!?-".contains(c)))?];
    let fits = inner.len() >= 2 && inner.starts_with(word) && !inner.ends_with([' ', '-']);
    (fits && rest[inner.len()..].starts_with('\'')).then_some(i + inner.len() + 2)
}

/// `'(?:[^'\\\n]|ESC)'`
fn match_char(t: &str, i: usize) -> Option<usize> {
    let c = t[i + 1..].chars().next()?;
    let j = match c {
        '\'' | '\n' => return None,
        '\\' => match_escape(t, i + 1, true)?,
        c => i + 1 + c.len_utf8(),
    };
    (t.as_bytes().get(j) == Some(&b'\'')).then_some(j + 1)
}

/// Whether one of the escapes in a text stands for a zero.
fn has_zero(text: &str) -> bool {
    let mut rest = text;
    while let Some(i) = rest.find('\\') {
        let escape = &rest[i + 1..];
        let digits = escape.strip_prefix("u{").and_then(|x| x.split('}').next()).or(escape.strip_prefix('x').and_then(|x| x.get(..2)));
        if escape.starts_with('0') || digits.is_some_and(|d| d.bytes().all(|b| b == b'0')) {
            return true;
        }
        rest = escape.get(1..).unwrap_or("");
    }
    false
}

/// `"(?:[^"\\\n]|ESC)*"`
fn match_string(t: &str, i: usize) -> Option<usize> {
    let mut j = i + 1;
    loop {
        let c = t[j..].chars().next()?;
        match c {
            '"' => return Some(j + 1),
            '\n' => return None,
            '\\' => j = match_escape(t, j, true)?,
            c => j += c.len_utf8(),
        }
    }
}

/// `b"(?:[ !#-\[\]-~]|ESC_BYTE)*"`
fn match_bytes(t: &str, i: usize) -> Option<usize> {
    let b = t.as_bytes();
    let mut j = i + 2;
    loop {
        match *b.get(j)? {
            b'"' => return Some(j + 1),
            b'\\' => j = match_escape(t, j, false)?,
            c if c == b' ' || c == b'!' || (0x23..=0x5b).contains(&c) || (0x5d..=0x7e).contains(&c) => j += 1,
            _ => return None,
        }
    }
}

/// `b'(?:[ -&(-\[\]-~]|ESC_BYTE)'`
fn match_byte(t: &str, i: usize) -> Option<usize> {
    let b = t.as_bytes();
    let j = match *b.get(i + 2)? {
        b'\\' => match_escape(t, i + 2, false)?,
        b'\'' => return None,
        c if (0x20..=0x7e).contains(&c) => i + 3,
        _ => return None,
    };
    (b.get(j) == Some(&b'\'')).then_some(j + 1)
}
