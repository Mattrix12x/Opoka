//! OP-Bin (REP-13, REP-14): a compact binary encoding with exactly one encoding per tree, and its
//! decoder. The semantic encoding that hashes are computed from is the same encoding without the
//! header and without trivia (REP-15).

use crate::{DecodeError, FieldInfo, FieldType, Kind, Node, Trivia, Value, LANGUAGE_VERSION, MAX_DEPTH};

/// `"OPB"` and NUL.
pub const MAGIC: [u8; 4] = [0x41, 0x58, 0x42, 0x00];
/// The version of the OP-Bin format.
pub const FORMAT_VERSION: u16 = 1;

/// The OP-Bin file of a tree. Trees with error nodes have no encoding (REP-7).
pub fn encode(root: &Node) -> Result<Vec<u8>, String> {
    root.validate()?;
    if root.has_errors() {
        return Err("a tree with error nodes has no OP-Bin encoding (REP-7)".into());
    }
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    string(&mut out, LANGUAGE_VERSION);
    node(&mut out, root, true);
    Ok(out)
}

/// The semantic encoding of a node: its encoding without the header and without trivia.
pub fn semantic(n: &Node) -> Result<Vec<u8>, String> {
    n.validate()?;
    if n.has_errors() {
        return Err("error nodes are never hashed (REP-7)".into());
    }
    let mut out = Vec::new();
    node(&mut out, n, false);
    Ok(out)
}

fn varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn string(out: &mut Vec<u8>, s: &str) {
    varint(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

fn strings(out: &mut Vec<u8>, items: &[String]) {
    varint(out, items.len() as u64);
    for s in items {
        string(out, s);
    }
}

fn node(out: &mut Vec<u8>, n: &Node, trivia: bool) {
    let info = n.kind.info();
    varint(out, n.kind.number() as u64);
    for (fi, v) in info.fields.iter().zip(&n.fields) {
        if fi.optional {
            if matches!(v, Value::Absent) {
                out.push(0);
                continue;
            }
            out.push(1);
        }
        match v {
            Value::Node(c) => node(out, c, trivia),
            Value::List(items) => {
                varint(out, items.len() as u64);
                for c in items {
                    node(out, c, trivia);
                }
            }
            Value::Text(s) => string(out, s),
            Value::Texts(items) => strings(out, items),
            Value::Flag(b) => out.push(*b as u8),
            Value::Word(i) => varint(out, *i as u64),
            Value::Absent => unreachable!("validated"),
        }
    }
    if trivia && info.attachable {
        let t = &n.trivia;
        strings(out, &t.leading);
        match &t.trailing {
            Some(c) => {
                out.push(1);
                string(out, c);
            }
            None => out.push(0),
        }
        strings(out, &t.end);
        out.push(t.blank_before as u8);
    }
}

/// Decodes an OP-Bin file. Anything that does not follow REP-13 is rejected with the offset of
/// the problem (REP-14). Whether the tree is canonical (REP-6) is checked by the syntax crate.
pub fn decode(bytes: &[u8]) -> Result<Node, DecodeError> {
    let mut r = Reader { b: bytes, i: 0 };
    if !bytes.starts_with(&MAGIC) {
        return Err(r.err("not an OP-Bin file: the magic number is wrong"));
    }
    r.i = 4;
    let version = r.bytes(2)?;
    if u16::from_le_bytes([version[0], version[1]]) != FORMAT_VERSION {
        return Err(DecodeError { offset: 4, message: format!("OP-Bin version {FORMAT_VERSION} is the only one") });
    }
    let at = r.i;
    if r.string()? != LANGUAGE_VERSION {
        return Err(DecodeError { offset: at, message: format!("the language version is not {LANGUAGE_VERSION}") });
    }
    let root = r.node(1)?;
    if r.i != bytes.len() {
        return Err(r.err("bytes after the root node"));
    }
    Ok(*root)
}

struct Reader<'a> {
    b: &'a [u8],
    i: usize,
}

impl Reader<'_> {
    fn err(&self, message: impl Into<String>) -> DecodeError {
        DecodeError { offset: self.i, message: message.into() }
    }

    fn bytes(&mut self, n: usize) -> Result<&[u8], DecodeError> {
        if self.b.len() - self.i < n {
            return Err(self.err("the input ends inside a value"));
        }
        let s = &self.b[self.i..self.i + n];
        self.i += n;
        Ok(s)
    }

    fn byte01(&mut self, what: &str) -> Result<bool, DecodeError> {
        let at = self.i;
        match self.bytes(1)?[0] {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(DecodeError { offset: at, message: format!("{what} must be 0 or 1") }),
        }
    }

    /// An unsigned LEB128 number in its shortest form, so each number has one encoding.
    fn varint(&mut self) -> Result<u64, DecodeError> {
        let at = self.i;
        let mut v: u64 = 0;
        for k in 0..10 {
            let byte = self.bytes(1)?[0];
            let part = (byte & 0x7f) as u64;
            if k == 9 && part > 1 {
                break;
            }
            v |= part << (7 * k);
            if byte & 0x80 == 0 {
                if k > 0 && byte == 0 {
                    return Err(DecodeError { offset: at, message: "a number is not in its shortest form".into() });
                }
                return Ok(v);
            }
        }
        Err(DecodeError { offset: at, message: "a number does not fit in 64 bits".into() })
    }

    /// A count of elements, each at least one byte long, so it cannot exceed what is left.
    fn count(&mut self) -> Result<usize, DecodeError> {
        let at = self.i;
        let n = self.varint()?;
        if n > (self.b.len() - self.i) as u64 {
            return Err(DecodeError { offset: at, message: "a count is larger than the rest of the input".into() });
        }
        Ok(n as usize)
    }

    fn string(&mut self) -> Result<String, DecodeError> {
        let n = self.count()?;
        let at = self.i;
        let s = self.bytes(n)?;
        String::from_utf8(s.to_vec()).map_err(|e| DecodeError { offset: at + e.utf8_error().valid_up_to(), message: "a string is not valid UTF-8".into() })
    }

    fn strings(&mut self) -> Result<Vec<String>, DecodeError> {
        let n = self.count()?;
        (0..n).map(|_| self.string()).collect()
    }

    /// A node at `depth`. This function and `child` are the whole recursion, so their frames are
    /// kept small: nodes are boxed, and everything else is read by other functions.
    fn node(&mut self, depth: usize) -> Result<Box<Node>, DecodeError> {
        let mut n = self.start(depth)?;
        for (k, fi) in n.kind.info().fields.iter().enumerate() {
            if fi.optional && !self.byte01("the presence byte of an optional field")? {
                continue;
            }
            n.fields[k] = match fi.ty {
                FieldType::Node(allowed) if fi.list => self.children(allowed, fi, depth)?,
                FieldType::Node(allowed) => Value::Node(self.child(allowed, fi, depth)?),
                _ => self.value(fi)?,
            };
        }
        if n.kind.info().attachable {
            n.trivia = self.trivia()?;
        }
        Ok(n)
    }

    fn child(&mut self, allowed: &[Kind], fi: &FieldInfo, depth: usize) -> Result<Box<Node>, DecodeError> {
        let at = self.i;
        let c = self.node(depth + 1)?;
        if !allowed.contains(&c.kind) {
            return Err(DecodeError { offset: at, message: format!("field `{}` cannot hold a `{}`", fi.name, c.kind.name()) });
        }
        Ok(c)
    }

    fn children(&mut self, allowed: &[Kind], fi: &FieldInfo, depth: usize) -> Result<Value, DecodeError> {
        let n = self.count()?;
        let mut v = Vec::new();
        for _ in 0..n {
            v.push(*self.child(allowed, fi, depth)?);
        }
        Ok(Value::List(v))
    }

    fn start(&mut self, depth: usize) -> Result<Box<Node>, DecodeError> {
        if depth > MAX_DEPTH {
            return Err(self.err(format!("the tree is more than {MAX_DEPTH} nodes deep (REP-20)")));
        }
        let at = self.i;
        let number = self.varint()?;
        let kind = u16::try_from(number)
            .ok()
            .and_then(Kind::from_number)
            .ok_or(DecodeError { offset: at, message: format!("there is no kind {number}") })?;
        if kind == Kind::Error {
            return Err(DecodeError { offset: at, message: "error nodes are never encoded in OP-Bin (REP-7)".into() });
        }
        Ok(Box::new(Node::new(kind)))
    }

    fn trivia(&mut self) -> Result<Trivia, DecodeError> {
        let mut t = Trivia { leading: self.strings()?, ..Trivia::default() };
        if self.byte01("the presence byte of a trailing comment")? {
            t.trailing = Some(self.string()?);
        }
        t.end = self.strings()?;
        t.blank_before = self.byte01("the blank-line flag")?;
        Ok(t)
    }

    /// The value of a field that holds no nodes.
    fn value(&mut self, fi: &FieldInfo) -> Result<Value, DecodeError> {
        Ok(match fi.ty {
            FieldType::Ident | FieldType::Lexeme if fi.list => Value::Texts(self.strings()?),
            FieldType::Ident | FieldType::Lexeme => Value::Text(self.string()?),
            FieldType::Flag => Value::Flag(self.byte01("a flag")?),
            FieldType::Word(words) => {
                let at = self.i;
                let w = self.varint()?;
                if w >= words.len() as u64 {
                    return Err(DecodeError { offset: at, message: format!("word {w} is out of range for field `{}`", fi.name) });
                }
                Value::Word(w as u8)
            }
            FieldType::Node(_) => unreachable!("read by `node`"),
        })
    }
}
