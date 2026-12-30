//! What the text forms of the representations share: names, numbers, texts in quotes, and a place in a
//! list of tokens.

use std::fmt::{self, Display, Write};

/// Bytes as a text in quotes.
pub struct Quoted<'t>(pub &'t [u8]);

impl Display for Quoted<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_char('"')?;
        for &b in self.0 {
            match b {
                b'"' | b'\\' => write!(f, "\\{}", b as char)?,
                b'\n' => f.write_str("\\n")?,
                b' '..=b'~' => f.write_char(b as char)?,
                _ => write!(f, "\\x{b:02x}")?,
            }
        }
        f.write_char('"')
    }
}

/// Why a text cannot be read, and where.
#[derive(Clone, PartialEq, Debug)]
pub struct ParseError {
    pub line: usize,
    pub column: usize,
    pub message: String,
}

impl Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.column, self.message)
    }
}

pub type Parsed<T> = Result<T, ParseError>;

#[derive(Clone, PartialEq, Debug)]
pub enum Token {
    Word(String),
    /// As it is written.
    Number(String),
    Text(Vec<u8>),
    Symbol(String),
    Sign(&'static str),
    End,
}

impl Display for Token {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Token::Word(w) | Token::Number(w) => write!(f, "`{w}`"),
            Token::Text(_) => f.write_str("a text"),
            Token::Symbol(s) => write!(f, "`@{s}`"),
            Token::Sign(s) => write!(f, "`{s}`"),
            Token::End => f.write_str("the end"),
        }
    }
}

const SIGNS: &[&str] = &["->", "...", "..", "(", ")", "[", "]", "{", "}", ",", ":", ";", "=", "+", "*", "!", "&"];

/// The tokens of a text, each with its offset.
pub fn tokens(text: &str) -> Parsed<Vec<(Token, usize)>> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b'$';
    while i < bytes.len() {
        let start = i;
        let b = bytes[i];
        let token = if b.is_ascii_whitespace() {
            i += 1;
            continue;
        } else if bytes[i..].starts_with(b"//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        } else if b == b'"' || b == b'@' && bytes.get(i + 1) == Some(&b'"') {
            i += if b == b'@' { 2 } else { 1 };
            let mut t = Vec::new();
            loop {
                match bytes.get(i) {
                    None | Some(b'\n') => return Err(error(text, start, "this text has no end")),
                    Some(b'"') => break,
                    Some(b'\\') => {
                        let (c, n) = match bytes.get(i + 1) {
                            Some(b'n') => (b'\n', 2),
                            Some(b'x') => match text.get(i + 2..i + 4).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                                Some(c) => (c, 4),
                                None => return Err(error(text, i, "`\\x` needs two hexadecimal digits")),
                            },
                            Some(c @ (b'"' | b'\\')) => (*c, 2),
                            _ => return Err(error(text, i, "only `\\n`, `\\\"`, `\\\\` and `\\x..` are known here")),
                        };
                        t.push(c);
                        i += n;
                        continue;
                    }
                    Some(c) => t.push(*c),
                }
                i += 1;
            }
            i += 1;
            if b == b'@' { Token::Symbol(String::from_utf8(t).map_err(|_| error(text, start, "a name is no UTF-8"))?) } else { Token::Text(t) }
        } else if b == b'@' {
            i += 1;
            while i < bytes.len() && word(bytes[i]) {
                i += 1;
            }
            Token::Symbol(text[start + 1..i].to_string())
        } else if b.is_ascii_digit() || b == b'-' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
            i += 1;
            // `0..1` are two numbers.
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' && bytes.get(i + 1) != Some(&b'.') || matches!(bytes[i], b'-' | b'+') && bytes[i - 1] == b'e' && !text[start..i].starts_with("0x")) {
                i += 1;
            }
            Token::Number(text[start..i].to_string())
        } else if b.is_ascii_alphabetic() || b == b'_' || b == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_alphanumeric) {
            while i < bytes.len() && word(bytes[i]) {
                i += 1;
            }
            Token::Word(text[start..i].to_string())
        } else if let Some(s) = SIGNS.iter().find(|s| text[i..].starts_with(**s)) {
            i += s.len();
            Token::Sign(s)
        } else {
            return Err(error(text, i, "this character has no meaning here"));
        };
        out.push((token, start));
    }
    out.push((Token::End, bytes.len()));
    Ok(out)
}

/// A problem at an offset.
pub fn error(text: &str, at: usize, message: impl Into<String>) -> ParseError {
    let before = &text[..at.min(text.len())];
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    ParseError { line, column, message: message.into() }
}

/// A place in the tokens of a text.
pub struct Cursor<'t> {
    pub text: &'t str,
    pub tokens: Vec<(Token, usize)>,
    pub at: usize,
}

impl<'t> Cursor<'t> {
    pub fn new(text: &'t str) -> Parsed<Cursor<'t>> {
        Ok(Cursor { text, tokens: tokens(text)?, at: 0 })
    }
    /// The offset of the next token.
    pub fn place(&self) -> usize {
        self.tokens[self.at].1
    }

    pub fn peek(&self) -> &Token {
        &self.tokens[self.at].0
    }
    pub fn advance(&mut self) -> Token {
        let t = self.tokens[self.at].0.clone();
        if t != Token::End {
            self.at += 1;
        }
        t
    }
    pub fn wrong(&self, message: impl Into<String>) -> ParseError {
        error(self.text, self.tokens[self.at].1, message)
    }
    /// About the token that has just been taken.
    pub fn wrong_before(&self, message: impl Into<String>) -> ParseError {
        let i = if *self.peek() == Token::End && self.tokens.len() > 1 && self.at + 1 == self.tokens.len() { self.at.saturating_sub(1) } else { self.at - 1 };
        error(self.text, self.tokens[i].1, message)
    }
    pub fn expected<T>(&self, what: &str) -> Parsed<T> {
        Err(self.wrong(format!("{what} is expected here, and this is {}", self.peek())))
    }
    pub fn takes(&mut self, sign: &str) -> bool {
        let there = matches!(self.peek(), Token::Sign(s) if *s == sign);
        self.at += there as usize;
        there
    }
    pub fn sign(&mut self, sign: &str) -> Parsed<()> {
        if self.takes(sign) { Ok(()) } else { self.expected(&format!("`{sign}`")) }
    }
    pub fn has(&mut self, word: &str) -> bool {
        let there = matches!(self.peek(), Token::Word(w) if w == word);
        self.at += there as usize;
        there
    }
    pub fn word(&mut self, word: &str) -> Parsed<()> {
        if self.has(word) { Ok(()) } else { self.expected(&format!("`{word}`")) }
    }
    pub fn any_word(&mut self, what: &str) -> Parsed<String> {
        if let Token::Word(w) = self.peek().clone() {
            self.at += 1;
            return Ok(w);
        }
        self.expected(what)
    }
    pub fn number(&mut self, what: &str, most: u64) -> Parsed<u64> {
        let Token::Number(n) = self.peek().clone() else { return self.expected(what) };
        match n.parse::<u64>() {
            Ok(v) if v <= most => {
                self.at += 1;
                Ok(v)
            }
            _ => Err(self.wrong(format!("{what} is a number from 0 to {most}"))),
        }
    }
    pub fn long(&mut self) -> Parsed<u128> {
        let Token::Number(n) = self.peek().clone() else { return self.expected("a number") };
        let v = n.parse().map_err(|_| self.wrong("this is no number of 128 bits without a sign"))?;
        self.at += 1;
        Ok(v)
    }
    pub fn bytes(&mut self) -> Parsed<Vec<u8>> {
        if let Token::Text(t) = self.peek().clone() {
            self.at += 1;
            return Ok(t);
        }
        self.expected("a text")
    }
    pub fn utf8(&mut self) -> Parsed<String> {
        let t = self.bytes()?;
        String::from_utf8(t).map_err(|_| self.wrong_before("this text is no UTF-8"))
    }
}
