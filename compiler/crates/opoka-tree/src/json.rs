//! OP-JSON (REP-11, REP-12): the canonical JSON text of a tree, and a decoder that accepts exactly
//! that text. Each tree has one text, so the text can be compared, stored and hashed as it is.

use crate::{DecodeError, FieldInfo, FieldType, Kind, Node, Trivia, Value, LANGUAGE_VERSION, MAX_DEPTH};

/// The version of the OP-JSON format (REP-11).
pub const FORMAT_VERSION: u32 = 1;

const HEAD: &str = r#"{"format":"op-json","version":1,"language":"#;

/// The canonical OP-JSON document of a tree. The tree must pass `Node::validate`.
pub fn encode(root: &Node) -> Result<String, String> {
    root.validate()?;
    let mut out = String::from(HEAD);
    string(&mut out, LANGUAGE_VERSION);
    out.push_str(r#","root":"#);
    node(&mut out, root);
    out.push('}');
    Ok(out)
}

/// The canonical text of one node, without the document around it.
pub fn encode_node(n: &Node) -> Result<String, String> {
    n.validate()?;
    let mut out = String::new();
    node(&mut out, n);
    Ok(out)
}

fn node(out: &mut String, n: &Node) {
    out.push_str(r#"{"kind":"#);
    string(out, n.kind.name());
    let info = n.kind.info();
    for (fi, v) in info.fields.iter().zip(&n.fields) {
        if matches!(v, Value::Absent) {
            continue;
        }
        out.push(',');
        string(out, fi.name);
        out.push(':');
        match v {
            Value::Node(c) => node(out, c),
            Value::List(items) => {
                out.push('[');
                for (i, c) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    node(out, c);
                }
                out.push(']');
            }
            Value::Text(s) => string(out, s),
            Value::Texts(items) => strings(out, items),
            Value::Flag(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Word(i) => match fi.ty {
                FieldType::Word(words) => string(out, words[*i as usize]),
                _ => unreachable!("validated"),
            },
            Value::Absent => unreachable!(),
        }
    }
    if info.attachable {
        let t = &n.trivia;
        if !t.leading.is_empty() {
            out.push_str(r#","leading":"#);
            strings(out, &t.leading);
        }
        if let Some(c) = &t.trailing {
            out.push_str(r#","trailing":"#);
            string(out, c);
        }
        if !t.end.is_empty() {
            out.push_str(r#","end":"#);
            strings(out, &t.end);
        }
        if t.blank_before {
            out.push_str(r#","blank_before":true"#);
        }
    }
    out.push('}');
}

fn strings(out: &mut String, items: &[String]) {
    out.push('[');
    for (i, s) in items.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        string(out, s);
    }
    out.push(']');
}

/// A JSON string as REP-12 writes it.
fn string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Decodes a canonical OP-JSON document. Anything else is rejected with the byte offset of the
/// first difference from canonical text (REP-14). The tree is checked against the schema; whether
/// it is canonical OP-Text (REP-6) is checked by the syntax crate.
pub fn decode(text: &str) -> Result<Node, DecodeError> {
    let mut r = Reader { b: text.as_bytes(), i: 0 };
    r.lit(HEAD)?;
    let at = r.i;
    if r.string()? != LANGUAGE_VERSION {
        return Err(DecodeError { offset: at, message: format!("the language version is not {LANGUAGE_VERSION}") });
    }
    r.lit(r#","root":"#)?;
    let root = r.node(1)?;
    r.lit("}")?;
    if r.i != r.b.len() {
        return Err(r.err("text after the end of the document"));
    }
    Ok(*root)
}

/// Decodes the canonical text of one node, as `encode_node` writes it.
pub fn decode_node(text: &str) -> Result<Node, DecodeError> {
    let mut r = Reader { b: text.as_bytes(), i: 0 };
    let n = r.node(1)?;
    if r.i != r.b.len() {
        return Err(r.err("text after the end of the node"));
    }
    Ok(*n)
}

fn misplaced(at: usize, fi: &FieldInfo, c: &Node) -> DecodeError {
    DecodeError { offset: at, message: format!("field `{}` cannot hold a `{}`", fi.name, c.kind.name()) }
}

struct Reader<'a> {
    b: &'a [u8],
    i: usize,
}

impl Reader<'_> {
    fn err(&self, message: impl Into<String>) -> DecodeError {
        DecodeError { offset: self.i, message: message.into() }
    }

    fn at(&self, s: &str) -> bool {
        self.b[self.i..].starts_with(s.as_bytes())
    }

    fn lit(&mut self, s: &str) -> Result<(), DecodeError> {
        if !self.at(s) {
            return Err(self.err(format!("expected `{s}`")));
        }
        self.i += s.len();
        Ok(())
    }

    /// A member key with its colon: `,"name":`.
    fn key(&mut self, name: &str) -> bool {
        let n = name.len();
        let ok = self.b.len() >= self.i + n + 4
            && self.b[self.i] == b','
            && self.b[self.i + 1] == b'"'
            && &self.b[self.i + 2..self.i + 2 + n] == name.as_bytes()
            && self.b[self.i + 2 + n] == b'"'
            && self.b[self.i + 3 + n] == b':';
        if ok {
            self.i += n + 4;
        }
        ok
    }

    fn string(&mut self) -> Result<String, DecodeError> {
        self.lit("\"")?;
        let mut out = String::new();
        loop {
            let start = self.i;
            let Some(&c) = self.b.get(self.i) else { return Err(self.err("unterminated string")) };
            match c {
                b'"' => {
                    self.i += 1;
                    return Ok(out);
                }
                b'\\' => {
                    let esc = self.b.get(self.i + 1).copied();
                    let (ch, len) = match esc {
                        Some(b'"') => ('"', 2),
                        Some(b'\\') => ('\\', 2),
                        Some(b'n') => ('\n', 2),
                        Some(b'r') => ('\r', 2),
                        Some(b't') => ('\t', 2),
                        Some(b'u') => {
                            let hex = self.b.get(self.i + 2..self.i + 6).unwrap_or_default();
                            let lower = hex.len() == 4 && hex.iter().all(|h| h.is_ascii_digit() || (b'a'..=b'f').contains(h));
                            let v = if lower { u32::from_str_radix(std::str::from_utf8(hex).unwrap(), 16).ok() } else { None };
                            match v {
                                Some(v) if v < 0x20 && !matches!(v, 0x09 | 0x0a | 0x0d) => (char::from_u32(v).unwrap(), 6),
                                _ => return Err(self.err("`\\u` is written only for control characters, as `\\u00xx` in lower case")),
                            }
                        }
                        _ => return Err(self.err("this escape is not used in canonical OP-JSON")),
                    };
                    out.push(ch);
                    self.i += len;
                }
                c if c < 0x20 => return Err(self.err("a control character must be escaped")),
                _ => {
                    // The input is a `str`, so it is valid UTF-8: copy up to the next quote, escape
                    // or control character.
                    let end = self.b[start..]
                        .iter()
                        .position(|&x| x == b'"' || x == b'\\' || x < 0x20)
                        .map_or(self.b.len(), |p| start + p);
                    out.push_str(std::str::from_utf8(&self.b[start..end]).unwrap());
                    self.i = end;
                }
            }
        }
    }

    fn strings(&mut self) -> Result<Vec<String>, DecodeError> {
        self.lit("[")?;
        let mut v = Vec::new();
        if self.at("]") {
            self.i += 1;
            return Ok(v);
        }
        loop {
            v.push(self.string()?);
            if self.at(",") {
                self.i += 1;
            } else {
                self.lit("]")?;
                return Ok(v);
            }
        }
    }

    /// A node at `depth`. This function and `child` are the whole recursion, so their frames are
    /// kept small: nodes are boxed, and everything else is read by other functions.
    fn node(&mut self, depth: usize) -> Result<Box<Node>, DecodeError> {
        let mut n = self.start(depth)?;
        for (k, fi) in n.kind.info().fields.iter().enumerate() {
            if self.present(fi, n.kind)? {
                n.fields[k] = match fi.ty {
                    FieldType::Node(allowed) if fi.list => self.children(allowed, fi, depth)?,
                    FieldType::Node(allowed) => Value::Node(self.child(allowed, fi, depth)?),
                    _ => self.value(fi)?,
                };
            }
        }
        self.finish(&mut n)?;
        Ok(n)
    }

    fn child(&mut self, allowed: &[Kind], fi: &FieldInfo, depth: usize) -> Result<Box<Node>, DecodeError> {
        let at = self.i;
        let c = self.node(depth + 1)?;
        if !allowed.contains(&c.kind) {
            return Err(misplaced(at, fi, &c));
        }
        Ok(c)
    }

    fn children(&mut self, allowed: &[Kind], fi: &FieldInfo, depth: usize) -> Result<Value, DecodeError> {
        self.lit("[")?;
        let mut v = Vec::new();
        if self.at("]") {
            self.i += 1;
            return Ok(Value::List(v));
        }
        loop {
            v.push(*self.child(allowed, fi, depth)?);
            if self.at(",") {
                self.i += 1;
            } else {
                self.lit("]")?;
                return Ok(Value::List(v));
            }
        }
    }

    /// The start of a node, up to its kind.
    fn start(&mut self, depth: usize) -> Result<Box<Node>, DecodeError> {
        if depth > MAX_DEPTH {
            return Err(self.err(format!("the tree is more than {MAX_DEPTH} nodes deep (REP-20)")));
        }
        self.lit(r#"{"kind":"#)?;
        let at = self.i;
        let name = self.string()?;
        match Kind::from_name(&name) {
            Some(kind) => Ok(Box::new(Node::new(kind))),
            None => Err(DecodeError { offset: at, message: format!("unknown kind `{name}`") }),
        }
    }

    /// Whether the next member is the field `fi`; only optional fields may be left out.
    fn present(&mut self, fi: &FieldInfo, kind: Kind) -> Result<bool, DecodeError> {
        if self.key(fi.name) {
            return Ok(true);
        }
        if fi.optional {
            return Ok(false);
        }
        Err(self.err(format!("expected field `{}` of `{}`", fi.name, kind.name())))
    }

    fn finish(&mut self, n: &mut Node) -> Result<(), DecodeError> {
        if n.kind.info().attachable {
            n.trivia = self.trivia()?;
        }
        self.lit("}")
    }

    /// The value of a field that holds no nodes.
    fn value(&mut self, fi: &FieldInfo) -> Result<Value, DecodeError> {
        match fi.ty {
            FieldType::Ident | FieldType::Lexeme if fi.list => Ok(Value::Texts(self.strings()?)),
            FieldType::Ident | FieldType::Lexeme => Ok(Value::Text(self.string()?)),
            FieldType::Flag => {
                if self.at("true") {
                    self.i += 4;
                    Ok(Value::Flag(true))
                } else {
                    self.lit("false")?;
                    Ok(Value::Flag(false))
                }
            }
            FieldType::Word(words) => {
                let at = self.i;
                let w = self.string()?;
                match words.iter().position(|x| *x == w) {
                    Some(p) => Ok(Value::Word(p as u8)),
                    None => Err(DecodeError { offset: at, message: format!("`{w}` is not one of {}", words.join(", ")) }),
                }
            }
            FieldType::Node(_) => unreachable!("read by `node`"),
        }
    }

    fn trivia(&mut self) -> Result<Trivia, DecodeError> {
        let mut t = Trivia::default();
        let nonempty = |r: &Reader, v: &[String]| if v.is_empty() { Err(r.err("an empty list is omitted")) } else { Ok(()) };
        if self.key("leading") {
            t.leading = self.strings()?;
            nonempty(self, &t.leading)?;
        }
        if self.key("trailing") {
            t.trailing = Some(self.string()?);
        }
        if self.key("end") {
            t.end = self.strings()?;
            nonempty(self, &t.end)?;
        }
        if self.key("blank_before") {
            self.lit("true")?;
            t.blank_before = true;
        }
        Ok(t)
    }
}
