//! LIR as text. What [`Module`]'s `Display` writes, [`parse`] reads back exactly, if the values of each
//! function are numbered in order ([`Function::renumber`]). `docs/IR.md` has the grammar.

use crate::lex::{error, Cursor, Parsed, Quoted, Token};
use crate::*;
use rustc_hash::FxHashMap as HashMap;
use std::fmt::{self, Display, Write};

// ---- writing ----

impl Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Type::I8 => f.write_str("i8"),
            Type::I16 => f.write_str("i16"),
            Type::I32 => f.write_str("i32"),
            Type::I64 => f.write_str("i64"),
            Type::I128 => f.write_str("i128"),
            Type::F32 => f.write_str("f32"),
            Type::F64 => f.write_str("f64"),
            Type::Ptr(0) => f.write_str("ptr"),
            Type::Ptr(n) => write!(f, "ptr{n}"),
            Type::Vector(l, n) => write!(f, "{}x{n}", l.of()),
        }
    }
}
impl Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "v{}", self.0)
    }
}
impl Display for Block {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "b{}", self.0)
    }
}

struct Name<'t>(&'t str);

impl Display for Name<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let plain = self.0.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '$') && !self.0.is_empty();
        if plain { write!(f, "@{}", self.0) } else { write!(f, "@{}", Quoted(self.0.as_bytes())) }
    }
}

fn list<T: Display>(items: impl IntoIterator<Item = T>) -> String {
    items.into_iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", ")
}

impl Display for Facts {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        for (on, word) in [(self.no_alias, "noalias"), (self.read_only, "readonly"), (self.non_null, "nonnull"), (self.extend == Extend::Zero, "zext"), (self.extend == Extend::Sign, "sext"), (self.passing == Passing::Copy, "copied"), (self.passing == Passing::Result, "result")] {
            if on {
                write!(f, " {word}")?;
            }
        }
        if self.bytes != 0 {
            write!(f, " bytes {}", self.bytes)?;
        }
        if self.align != 0 {
            write!(f, " align {}", self.align)?;
        }
        if let Some((a, b)) = self.range {
            write!(f, " range {a}..{b}")?;
        }
        Ok(())
    }
}
impl Display for Param {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}{}", self.ty, self.facts)
    }
}

/// The parameters of a signature. Behind `...` are those that have no names.
fn params(s: &Signature) -> String {
    let mut all: Vec<String> = s.params.iter().map(Param::to_string).collect();
    if let Some(n) = s.named {
        all.insert(all.len().min(n as usize), "...".into());
    }
    list(all)
}

/// What comes after the parameters of a signature.
fn results(s: &Signature) -> String {
    match &s.results[..] {
        [] => String::new(),
        [one] => format!(" -> {one}"),
        more => format!(" -> ({})", list(more)),
    }
}

/// Nothing is said of a function that may do anything.
fn may(s: &Signature) -> String {
    if s.may == Effects::ALL { String::new() } else { format!(" may [{}]", list(s.may.names())) }
}

impl Display for Signature {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}({}){}{}", if self.c { "c " } else { "" }, params(self), results(self), may(self))
    }
}

impl Display for Module {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "lir 1\ntarget {}", Quoted(self.target.name.as_bytes()))?;
        if !self.features.is_empty() {
            write!(f, " with {}", Quoted(self.features.to_string().as_bytes()))?;
        }
        f.write_char('\n')?;
        for file in &self.files {
            writeln!(f, "file {}", Quoted(file.as_bytes()))?;
        }
        for d in &self.data {
            f.write_str("\ndata ")?;
            linkage(f, d.linkage)?;
            write!(f, "{}{} align {}", Name(&d.name), if d.writable { " write" } else { "" }, d.align)?;
            if let Some(s) = &d.section {
                write!(f, " section {}", Quoted(s.as_bytes()))?;
            }
            if d.linkage != Linkage::Import {
                write!(f, " = {}", Bytes(&d.bytes))?;
            }
            if !d.addresses.is_empty() {
                write!(f, " with {}", list(d.addresses.iter().map(|(at, s)| format!("{at}: {}", self.symbol(s)))))?;
            }
        }
        if !self.data.is_empty() {
            f.write_char('\n')?;
        }
        for function in &self.functions {
            write!(f, "\n{}", Shown(self, function))?;
        }
        Ok(())
    }
}

fn linkage(f: &mut fmt::Formatter, l: Linkage) -> fmt::Result {
    f.write_str(match l {
        Linkage::Local => "",
        Linkage::Export => "export ",
        Linkage::Weak => "weak ",
        Linkage::Import => "import ",
        Linkage::Hidden => "hidden ",
    })
}

/// Bytes as strings and runs of zeros.
struct Bytes<'t>(&'t [u8]);

impl Display for Bytes<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let mut rest = self.0;
        let mut first = true;
        while first || !rest.is_empty() {
            if !std::mem::take(&mut first) {
                f.write_str(", ")?;
            }
            let zeros = rest.iter().take_while(|b| **b == 0).count();
            if zeros >= 8 {
                write!(f, "zero {zeros}")?;
                rest = &rest[zeros..];
                continue;
            }
            // Up to the next long run of zeros.
            let end = (zeros..rest.len()).find(|&i| rest[i..].iter().take(8).filter(|b| **b == 0).count() == 8).unwrap_or(rest.len());
            write!(f, "{}", Quoted(&rest[..end]))?;
            rest = &rest[end..];
        }
        Ok(())
    }
}

impl Module {
    fn symbol(&self, s: &Symbol) -> String {
        match s {
            Symbol::Func(x) => self.functions.get(x.index()).map_or(format!("@?{}", x.0), |f| Name(&f.name).to_string()),
            Symbol::Data(d, o) => self.data.get(d.index()).map_or(format!("@?{}", d.0), |d| Name(&d.name).to_string()) + &plus(*o),
        }
    }
    /// One function as text.
    pub fn show(&self, f: &Function) -> String {
        Shown(self, f).to_string()
    }
}

fn plus(offset: i32) -> String {
    match offset {
        0 => String::new(),
        1.. => format!("+{offset}"),
        _ => offset.to_string(),
    }
}

struct Shown<'t>(&'t Module, &'t Function);

impl Display for Shown<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let Shown(m, x) = self;
        let s = &x.signature;
        f.write_str("fn ")?;
        linkage(f, x.linkage)?;
        write!(f, "{}", Name(&x.name))?;
        if !x.shown.is_empty() {
            write!(f, " {}", Quoted(x.shown.as_bytes()))?;
        }
        if let Some((file, line)) = x.place {
            write!(f, " in {file}:{line}")?;
        }
        if s.c {
            f.write_str(" c")?;
        }
        match x.blocks.first() {
            Some(entry) => write!(f, " ({})", list(entry.params.iter().zip(&s.params).map(|(v, p)| format!("{v}: {p}"))))?,
            None => write!(f, " ({})", params(s))?,
        }
        f.write_str(&results(s))?;
        let a = &x.attributes;
        for (on, word) in [(a.cold, "cold"), (a.never_returns, "noreturn"), (a.inline == Some(true), "inline"), (a.inline == Some(false), "noinline"), (a.naked, "naked")] {
            if on {
                write!(f, " {word}")?;
            }
        }
        if a.align != 0 {
            write!(f, " aligned {}", a.align)?;
        }
        if let Some(s) = &a.section {
            write!(f, " section {}", Quoted(s.as_bytes()))?;
        }
        if !a.features.is_empty() {
            write!(f, " with {}", Quoted(a.features.to_string().as_bytes()))?;
        }
        f.write_str(&may(s))?;
        if x.blocks.is_empty() {
            return f.write_char('\n');
        }
        f.write_str(" {\n")?;
        for (i, s) in x.slots.iter().enumerate() {
            writeln!(f, "  slot s{i} {} align {}", s.size, s.align)?;
        }
        for (i, b) in x.blocks.iter().enumerate() {
            write!(f, "b{i}")?;
            if i > 0 && !b.params.is_empty() {
                write!(f, "({})", list(b.params.iter().map(|v| format!("{v}: {}", x.ty(*v)))))?;
            }
            writeln!(f, "{}:", if b.cold { " cold" } else { "" })?;
            for i in &b.insts {
                f.write_str("  ")?;
                if !i.results.is_empty() {
                    write!(f, "{} = ", list(&i.results))?;
                }
                writeln!(f, "{}{}", op(m, x, &i.op), at(x, i.at))?;
            }
            writeln!(f, "  {}{}", end(x, &b.end), at(x, b.at))?;
        }
        f.write_str("}\n")
    }
}

/// The file is only written if it is another one than that of the function.
fn at(f: &Function, l: Loc) -> String {
    match f.place {
        _ if l == Loc::default() => String::new(),
        Some((file, _)) if file == l.file => format!(" !{}:{}", l.line, l.column),
        _ => format!(" !{}:{}:{}", l.file, l.line, l.column),
    }
}

fn address(m: &Module, a: &Address) -> String {
    let base = match a.base {
        Base::Value(v) => v.to_string(),
        Base::Slot(s) => format!("s{}", s.0),
        Base::Data(d) => m.data.get(d.index()).map_or(format!("@?{}", d.0), |d| Name(&d.name).to_string()),
    };
    base + &plus(a.offset)
}

fn access(ty: Type, a: &Access) -> String {
    let mut out = String::new();
    if a.align != ty.size() {
        let _ = write!(out, " align {}", a.align);
    }
    for (on, word) in [(a.volatile, "volatile"), (a.constant, "constant")] {
        if on {
            let _ = write!(out, " {word}");
        }
    }
    if let Some((x, y)) = a.range {
        let _ = write!(out, " range {x}..{y}");
    }
    out
}

fn op(m: &Module, x: &Function, o: &Op) -> String {
    let ty = |v: &Value| x.values.get(v.index()).map_or("?".to_string(), Type::to_string);
    let kind = |v: &Value| x.values.get(v.index()).copied().unwrap_or(Type::I8);
    let place = |a: &Address| address(m, a);
    let function = |f: &Func| m.functions.get(f.index()).map_or(format!("@?{}", f.0), |f| Name(&f.name).to_string());
    match o {
        Op::Int(t, v) => format!("int {t} {}", number(*t, *v)),
        Op::Float(t, v) => format!("float {t} {}", float(*t, *v)),
        Op::Func(f) => format!("func {}", function(f)),
        Op::Address(a) => format!("addr {}", place(a)),
        Op::Offset(p, n, stride) => format!("offset {p}, {n} * {stride}"),
        Op::Unary(k, a) => format!("{} {} {a}", k.name(), ty(a)),
        Op::Binary(k, a, b) => format!("{} {} {a}, {b}", k.name(), ty(a)),
        Op::Overflowing(k, a, b) => format!("{} {} {a}, {b}", k.name(), ty(a)),
        Op::Compare(k, a, b) => format!("icmp.{} {} {a}, {b}", k.name(), ty(a)),
        Op::FloatCompare(k, a, b) => format!("fcmp.{} {} {a}, {b}", k.name(), ty(a)),
        Op::Select(c, a, b) => format!("select {} {c}, {a}, {b}", ty(a)),
        Op::Convert(k, a, t) => format!("{} {t} {a}", k.name()),
        Op::Load(t, a, how) => format!("load {t} {}{}{}", place(a), access(*t, how), if how.written { "" } else { " unwritten" }),
        Op::Store(v, a, how) => format!("store {} {v}, {}{}", ty(v), place(a), access(kind(v), how)),
        Op::Copy { to, from, bytes, align, overlap } => format!("copy {to}, {from}, {bytes} align {align}{}", if *overlap { " overlap" } else { "" }),
        Op::Fill { to, byte, bytes, align } => format!("fill {to}, {byte}, {bytes} align {align}"),
        Op::AtomicLoad(t, a, o) => format!("atomic.load {t} {} {}", place(a), o.name()),
        Op::AtomicStore(v, a, o) => format!("atomic.store {} {v}, {} {}", ty(v), place(a), o.name()),
        Op::AtomicUpdate(k, a, v, o) => format!("atomic.{} {} {}, {v} {}", k.name(), ty(v), place(a), o.name()),
        Op::AtomicExchange(a, v, w, o, p) => format!("atomic.cas {} {}, {v}, {w} {}, {}", ty(v), place(a), o.name(), p.name()),
        Op::Fence(o, signal) => format!("fence {}{}", o.name(), if *signal { " signal" } else { "" }),
        Op::Pause => "pause".into(),
        Op::Call(Callee::Known(f), args) => format!("call {}({})", function(f), list(args)),
        Op::Call(Callee::Pointer(p, s), args) => format!("call {p}({}) as {s}", list(args)),
        Op::Splat(a, n) => format!("splat {}x{n} {a}", ty(a)),
        Op::Lane(a, i) => format!("lane {a}, {i}"),
        Op::WithLane(a, i, b) => format!("with.lane {a}, {i}, {b}"),
        Op::Shuffle(a, b, lanes) => format!("shuffle {a}, {b} [{}]", list(lanes)),
        Op::Asm(a) => asm(m, a),
    }
}

fn asm(m: &Module, a: &Asm) -> String {
    let operands = a.operands.iter().map(|o| {
        let register = match &o.register {
            Register::Class(c) => c.clone(),
            Register::Named(n) => Quoted(n.as_bytes()).to_string(),
            Register::Symbol(s) => m.symbol(s),
        };
        let input = o.input.map_or(String::new(), |v| format!(" {v}"));
        let output = match o.output {
            Some(t) => format!(" {} {t}", if o.late { "lateout" } else { "out" }),
            None if o.late => " late".into(),
            None => String::new(),
        };
        format!("{register}{}{input}{output}", if o.input.is_some() { " in" } else { "" })
    });
    let o = &a.options;
    let words = [(o.pure, "pure"), (o.no_memory, "nomem"), (o.read_only, "readonly"), (o.no_stack, "nostack"), (o.keeps_flags, "preserves_flags"), (o.no_return, "noreturn")];
    let words: String = words.iter().filter(|w| w.0).map(|w| format!(" {}", w.1)).collect();
    format!("asm {} [{}]{words}", Quoted(a.template.as_bytes()), list(operands))
}

/// A number, with a sign if its type's highest bit is set.
fn number(t: Type, v: u128) -> String {
    let bits = t.bits().min(128);
    let negative = !t.is_ptr() && bits > 0 && v >> (bits - 1) & 1 == 1;
    if negative && bits < 128 { ((v as i128) - (1i128 << bits)).to_string() } else if negative { (v as i128).to_string() } else { v.to_string() }
}
fn float(t: Type, bits: u64) -> String {
    let (v, shown) = if t == Type::F32 { let v = f32::from_bits(bits as u32); (v as f64, format!("{v:?}")) } else { let v = f64::from_bits(bits); (v, format!("{v:?}")) };
    // The bits of a NaN say more than its name.
    if v.is_finite() { shown } else { format!("0x{bits:x}") }
}

fn target(t: &Target) -> String {
    if t.args.is_empty() { t.block.to_string() } else { format!("{}({})", t.block, list(&t.args)) }
}

fn end(x: &Function, e: &End) -> String {
    match e {
        End::Jump(t) => format!("jump {}", target(t)),
        End::Branch(c, a, b, likely) => {
            let word = match likely {
                Some(true) => " likely",
                Some(false) => " unlikely",
                None => "",
            };
            format!("br {c}, {}, {}{word}", target(a), target(b))
        }
        End::Switch(v, cases, other) => {
            let t = x.values.get(v.index()).copied().unwrap_or(Type::I64);
            format!("switch {t} {v}, {} [{}]", target(other), list(cases.iter().map(|(c, to)| format!("{}: {}", number(t, *c), target(to)))))
        }
        End::Return(v) if v.is_empty() => "return".into(),
        End::Return(v) => format!("return {}", list(v)),
        End::Trap => "trap".into(),
        End::Unreachable => "unreachable".into(),
    }
}

// ---- reading ----

struct Parser<'t> {
    cursor: Cursor<'t>,
    functions: HashMap<String, Func>,
    data: HashMap<String, DataId>,
    /// For each function: the token after its name, and what it returns if that has been asked.
    declared: Vec<(usize, Option<Vec<Type>>)>,
    /// The file of the function that is read.
    file: Option<u32>,
    /// The bytes of data that `zero` has made so far.
    zeros: u64,
    /// In a function: which numbers of values and blocks stand for what.
    values: HashMap<u32, Value>,
    types: Vec<Option<Type>>,
    /// Where each value was first mentioned, by its number, and what its type is said to be.
    said: Vec<(Value, Type, usize)>,
    mentioned: Vec<usize>,
    places: Places,
    /// What the module is for, once that is read.
    machine: &'static opoka_target::Target,
}

impl<'t> std::ops::Deref for Parser<'t> {
    type Target = Cursor<'t>;
    fn deref(&self) -> &Cursor<'t> {
        &self.cursor
    }
}
impl std::ops::DerefMut for Parser<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.cursor
    }
}

/// Where the parts of a module stand in its text.
#[derive(Clone, Debug, Default)]
pub struct Places {
    /// The function, the block and the instruction, as [`crate::Invalid`] names them.
    offsets: HashMap<(u32, Option<u32>, Option<usize>), usize>,
}

impl Places {
    /// The line and the column of what a problem is about. What concerns the whole module is at the
    /// start.
    pub fn of(&self, text: &str, problem: &crate::Invalid) -> (usize, usize) {
        let Some(f) = problem.function else { return (1, 1) };
        let b = problem.block.map(|b| b.0);
        let at = self.offsets.get(&(f.0, b, problem.inst)).or_else(|| self.offsets.get(&(f.0, b, None))).or_else(|| self.offsets.get(&(f.0, None, None)));
        let e = error(text, at.copied().unwrap_or(0), "");
        (e.line, e.column)
    }
}

/// Reads a module.
pub fn parse(text: &str) -> Parsed<Module> {
    parse_with_places(text).map(|x| x.0)
}

/// Reads a module, and remembers where everything stands.
pub fn parse_with_places(text: &str) -> Parsed<(Module, Places)> {
    let mut p = Parser { cursor: Cursor::new(text)?, functions: HashMap::default(), data: HashMap::default(), declared: Vec::new(), file: None, zeros: 0, values: HashMap::default(), types: Vec::new(), said: Vec::new(), mentioned: Vec::new(), places: Places::default(), machine: Default::default() };
    p.names()?;
    let mut m = Module::default();
    p.word("lir")?;
    let version = p.number("the version", 1000)?;
    if version != 1 {
        return Err(p.wrong_before("only version 1 is known"));
    }
    if p.has("target") {
        let name = p.utf8()?;
        p.machine = opoka_target::Target::named(&name).ok_or_else(|| p.wrong_before(format!("this compiler knows no target `{name}`")))?;
        m.target = p.machine;
        if p.has("with") {
            m.features = p.features()?;
        }
    }
    loop {
        match p.advance() {
            Token::Word(w) if w == "file" => m.files.push(p.utf8()?),
            Token::Word(w) if w == "data" => m.data.push(p.data()?),
            Token::Word(w) if w == "fn" => {
                let f = p.function(m.functions.len() as u32)?;
                m.functions.push(f);
            }
            Token::End => return Ok((m, p.places)),
            other => return Err(p.wrong_before(format!("`file`, `data` or `fn` is expected here, and this is {other}"))),
        }
    }
}

impl Parser<'_> {
    /// Finds the names of all functions and data first, because they can be used before they stand there.
    fn names(&mut self) -> Parsed<()> {
        let mut depth = 0;
        for i in 0..self.tokens.len() {
            match &self.tokens[i].0 {
                Token::Sign("{") => depth += 1,
                Token::Sign("}") => depth -= 1,
                Token::Word(w) if depth == 0 && (w == "fn" || w == "data") => {
                    let mut k = i + 1;
                    if matches!(&self.tokens[k].0, Token::Word(w) if matches!(&**w, "import" | "export" | "weak" | "hidden")) {
                        k += 1;
                    }
                    let Token::Symbol(name) = self.tokens[k].0.clone() else { continue };
                    let taken = if w == "fn" {
                        let id = Func(self.functions.len() as u32);
                        self.declared.push((k + 1, None));
                        self.data.contains_key(&name) || self.functions.insert(name.clone(), id).is_some()
                    } else {
                        let id = DataId(self.data.len() as u32);
                        self.functions.contains_key(&name) || self.data.insert(name.clone(), id).is_some()
                    };
                    if taken {
                        self.at = k;
                        return Err(self.wrong(format!("`@{name}` is declared twice")));
                    }
                }
                _ => {}
            }
        }
        self.at = 0;
        Ok(())
    }

    /// Things with commas between them, up to a closing sign.
    fn list<T>(&mut self, close: &str, mut item: impl FnMut(&mut Self) -> Parsed<T>) -> Parsed<Vec<T>> {
        let mut out = Vec::new();
        while !self.takes(close) {
            if !out.is_empty() {
                self.sign(",")?;
            }
            out.push(item(self)?);
        }
        Ok(out)
    }

    // ---- types ----

    fn ty(&mut self) -> Parsed<Type> {
        let w = self.any_word("a type")?;
        self.type_named(&w).ok_or_else(|| self.wrong_before(format!("there is no type `{w}`")))
    }
    fn type_named(&self, w: &str) -> Option<Type> {
        let plain = |w: &str| {
            Some(match w {
                "i8" => Type::I8,
                "i16" => Type::I16,
                "i32" => Type::I32,
                "i64" => Type::I64,
                "i128" => Type::I128,
                "f32" => Type::F32,
                "f64" => Type::F64,
                "ptr" => PTR,
                _ => return None,
            })
        };
        plain(w).or_else(|| {
            if let Some(n) = w.strip_prefix("ptr") {
                return n.parse().ok().filter(|n| *n != 0).map(Type::Ptr);
            }
            let (l, n) = w.split_once('x')?;
            let n = n.parse().ok().filter(|n| (2..=64).contains(n))?;
            Some(Type::Vector(lane_of(plain(l)?)?, n))
        })
    }
    fn range(&mut self) -> Parsed<(u128, u128)> {
        let a = self.long()?;
        self.sign("..")?;
        Ok((a, self.long()?))
    }
    fn param(&mut self) -> Parsed<Param> {
        let ty = self.ty()?;
        let mut f = Facts::default();
        loop {
            if self.has("noalias") {
                f.no_alias = true;
            } else if self.has("readonly") {
                f.read_only = true;
            } else if self.has("nonnull") {
                f.non_null = true;
            } else if self.has("zext") {
                f.extend = Extend::Zero;
            } else if self.has("sext") {
                f.extend = Extend::Sign;
            } else if self.has("copied") {
                f.passing = Passing::Copy;
            } else if self.has("result") {
                f.passing = Passing::Result;
            } else if self.has("bytes") {
                f.bytes = self.number("a size", u64::MAX)?;
            } else if self.has("align") {
                f.align = self.number("an alignment", 1 << 30)? as u32;
            } else if self.has("range") {
                f.range = Some(self.range()?);
            } else {
                return Ok(Param { ty, facts: f });
            }
        }
    }
    fn results(&mut self) -> Parsed<Vec<Param>> {
        if !self.takes("->") {
            return Ok(Vec::new());
        }
        if self.takes("(") { self.list(")", Self::param) } else { Ok(vec![self.param()?]) }
    }
    fn signature(&mut self) -> Parsed<Signature> {
        let c = self.has("c");
        self.sign("(")?;
        let (params, named) = self.params(Self::param)?;
        let results = self.results()?;
        let may = if self.has("may") { self.effects()? } else { Effects::ALL };
        Ok(Signature { c, params, named, results, may })
    }
    /// Parameters up to the end of the list, and how many stand before `...`, if that is there.
    fn params(&mut self, mut param: impl FnMut(&mut Self) -> Parsed<Param>) -> Parsed<(Vec<Param>, Option<u32>)> {
        let mut named = None;
        let mut count = 0;
        let all = self.list(")", |p| {
            if named.is_none() && p.takes("...") {
                named = Some(count);
                return Ok(None);
            }
            count += 1;
            param(p).map(Some)
        })?;
        Ok((all.into_iter().flatten().collect(), named))
    }
    fn effects(&mut self) -> Parsed<Effects> {
        self.sign("[")?;
        let mut e = Effects::NONE;
        self.list("]", |p| {
            *match p.any_word("an effect")?.as_str() {
                "alloc" => &mut e.alloc,
                "block" => &mut e.block,
                "io" => &mut e.io,
                "suspend" => &mut e.suspend,
                "trap" => &mut e.trap,
                w => return Err(p.wrong_before(format!("there is no effect `{w}`"))),
            } = true;
            Ok(())
        })?;
        Ok(e)
    }

    /// What a processor has, behind `with`.
    fn features(&mut self) -> Parsed<opoka_target::Features> {
        let mut all = opoka_target::Features::default();
        for f in self.utf8()?.split(',') {
            all.add(self.machine, f).map_err(|e| self.wrong_before(e))?;
        }
        Ok(all)
    }

    // ---- data ----

    fn linkage(&mut self) -> Linkage {
        if self.has("import") {
            Linkage::Import
        } else if self.has("export") {
            Linkage::Export
        } else if self.has("weak") {
            Linkage::Weak
        } else if self.has("hidden") {
            Linkage::Hidden
        } else {
            Linkage::Local
        }
    }
    fn declared(&mut self) -> Parsed<String> {
        if let Token::Symbol(s) = self.peek().clone() {
            self.at += 1;
            return Ok(s);
        }
        self.expected("a name with `@`")
    }
    fn plus(&mut self) -> Parsed<i32> {
        if self.takes("+") {
            return Ok(self.number("an offset", i32::MAX as u64)? as i32);
        }
        if let Token::Number(n) = self.peek().clone()
            && n.starts_with('-') {
                let v = n.parse().map_err(|_| self.wrong("this offset is too far"))?;
                self.at += 1;
                return Ok(v);
            }
        Ok(0)
    }
    fn data(&mut self) -> Parsed<Data> {
        let linkage = self.linkage();
        let name = self.declared()?;
        let writable = self.has("write");
        self.word("align")?;
        let align = self.number("an alignment", 1 << 30)? as u32;
        let section = self.section()?;
        let mut bytes = Vec::new();
        if linkage != Linkage::Import {
            self.sign("=")?;
            loop {
                if self.has("zero") {
                    // A short text cannot ask for more memory than this.
                    let most = MOST_BYTES - self.zeros;
                    let n = self.number("a number of zeros", most)?;
                    self.zeros += n;
                    bytes.resize(bytes.len() + n as usize, 0);
                } else {
                    bytes.extend(self.bytes()?);
                }
                if !self.takes(",") {
                    break;
                }
            }
        }
        let mut addresses = Vec::new();
        if self.has("with") {
            loop {
                let at = self.number("an offset", u32::MAX as u64)? as u32;
                self.sign(":")?;
                addresses.push((at, self.symbol()?));
                if !self.takes(",") {
                    break;
                }
            }
        }
        Ok(Data { name, linkage, writable, align, bytes, addresses, section })
    }
    fn section(&mut self) -> Parsed<Option<String>> {
        if self.has("section") { self.utf8().map(Some) } else { Ok(None) }
    }
    /// The name of a function or of data, and how far into it.
    fn symbol(&mut self) -> Parsed<Symbol> {
        let name = self.declared()?;
        Ok(match (self.functions.get(&name), self.data.get(&name)) {
            (Some(f), _) => Symbol::Func(*f),
            (_, Some(d)) => Symbol::Data(*d, self.plus()?),
            _ => return Err(self.wrong_before(format!("nothing is called `@{name}`"))),
        })
    }

    // ---- functions ----

    /// The number in a word such as `v12`.
    fn numbered(w: &str, letter: char) -> Option<u32> {
        let n = w.strip_prefix(letter)?;
        n.parse().ok().filter(|_| n.bytes().all(|b| b.is_ascii_digit()))
    }
    fn value(&mut self) -> Parsed<Value> {
        let place = self.tokens[self.at].1;
        let Token::Word(w) = self.peek() else { return self.expected("a value") };
        let Some(n) = Self::numbered(w, 'v') else { return self.expected("a value") };
        self.at += 1;
        Ok(self.valued(n, place))
    }
    fn valued(&mut self, n: u32, place: usize) -> Value {
        let new = Value(self.types.len() as u32);
        let v = *self.values.entry(n).or_insert(new);
        if v == new {
            self.types.push(None);
            self.mentioned.push(place);
        }
        v
    }
    /// A value of a type that the text says.
    fn typed(&mut self, ty: Type) -> Parsed<Value> {
        let place = self.tokens[self.at].1;
        let v = self.value()?;
        self.said.push((v, ty, place));
        Ok(v)
    }
    fn define(&mut self, v: Value, ty: Type, place: usize) -> Parsed<()> {
        if self.types[v.index()].replace(ty).is_some() {
            return Err(error(self.text, place, "this value is defined twice"));
        }
        Ok(())
    }
    fn block(&mut self) -> Parsed<Block> {
        let Token::Word(w) = self.peek() else { return self.expected("a block") };
        let Some(n) = Self::numbered(w, 'b') else { return self.expected("a block") };
        self.at += 1;
        Ok(Block(n))
    }
    fn target(&mut self) -> Parsed<Target> {
        let block = self.block()?;
        let args = if self.takes("(") { self.list(")", Self::value)? } else { Vec::new() };
        Ok(Target { block, args })
    }
    fn loc(&mut self) -> Parsed<Loc> {
        if !self.takes("!") {
            return Ok(Loc::default());
        }
        let first = self.number("a line", u32::MAX as u64)? as u32;
        self.sign(":")?;
        let second = self.number("a column", u32::MAX as u64)? as u32;
        if self.takes(":") {
            return Ok(Loc { file: first, line: second, column: self.number("a column", u32::MAX as u64)? as u32 });
        }
        match self.file {
            Some(file) => Ok(Loc { file, line: first, column: second }),
            None => Err(self.wrong_before("the function has no file, so a position needs one in front: `!FILE:LINE:COLUMN`")),
        }
    }

    /// What stands between the name of a function and its parameters: the name to show, its file and
    /// line, and if it follows the rules of C.
    fn before_parameters(&mut self, f: &mut Function) -> Parsed<()> {
        if let Token::Text(_) = self.peek() {
            f.shown = self.utf8()?;
        }
        if self.has("in") {
            let file = self.number("a file", u32::MAX as u64)? as u32;
            self.sign(":")?;
            f.place = Some((file, self.number("a line", u32::MAX as u64)? as u32));
        }
        f.signature.c = self.has("c");
        self.sign("(")
    }

    fn function(&mut self, number: u32) -> Parsed<Function> {
        (self.values, self.types, self.said, self.mentioned) = Default::default();
        self.places.offsets.insert((number, None, None), self.tokens[self.at - 1].1);
        let mut f = Function { linkage: self.linkage(), name: self.declared()?, ..Function::default() };
        self.before_parameters(&mut f)?;
        self.file = f.place.map(|p| p.0);
        let mut entry = Vec::new();
        let (params, named) = self.params(|p| {
            let place = p.tokens[p.at].1;
            if matches!(p.peek(), Token::Word(w) if Self::numbered(w, 'v').is_some()) {
                let v = p.value()?;
                p.sign(":")?;
                let x = p.param()?;
                p.define(v, x.ty, place)?;
                entry.push(v);
                return Ok(x);
            }
            p.param()
        })?;
        (f.signature.params, f.signature.named, f.signature.results) = (params, named, self.results()?);
        loop {
            let a = &mut f.attributes;
            if self.has("cold") {
                a.cold = true;
            } else if self.has("noreturn") {
                a.never_returns = true;
            } else if self.has("inline") {
                a.inline = Some(true);
            } else if self.has("noinline") {
                a.inline = Some(false);
            } else if self.has("naked") {
                a.naked = true;
            } else if self.has("aligned") {
                a.align = self.number("an alignment", 1 << 30)? as u32;
            } else if self.has("section") {
                a.section = Some(self.utf8()?);
            } else if self.has("with") {
                a.features = self.features()?;
            } else if self.has("may") {
                f.signature.may = self.effects()?;
            } else {
                break;
            }
        }
        if !self.takes("{") {
            if entry.is_empty() {
                return Ok(f);
            }
            return self.expected("`{`");
        }
        if entry.len() != f.signature.params.len() {
            return Err(self.wrong_before("the parameters of a function with a body have names: `v0: i32`"));
        }
        while self.has("slot") {
            let w = self.any_word("a slot")?;
            if Self::numbered(&w, 's') != Some(f.slots.len() as u32) {
                return Err(self.wrong_before(format!("the next slot is `s{}`", f.slots.len())));
            }
            let size = self.number("a size", u32::MAX as u64)? as u32;
            self.word("align")?;
            f.slots.push(SlotData { size, align: self.number("an alignment", 1 << 30)? as u32 });
        }
        while !self.takes("}") {
            let b = self.block()?;
            if b.index() != f.blocks.len() {
                return Err(self.wrong_before(format!("the next block is `b{}`", f.blocks.len())));
            }
            let mut params = if f.blocks.is_empty() { std::mem::take(&mut entry) } else { Vec::new() };
            if self.takes("(") {
                if f.blocks.is_empty() {
                    return Err(self.wrong_before("the parameters of the first block are those of the function"));
                }
                params = self.list(")", |p| {
                    let place = p.tokens[p.at].1;
                    let v = p.value()?;
                    p.sign(":")?;
                    let ty = p.ty()?;
                    p.define(v, ty, place)?;
                    Ok(v)
                })?;
            }
            let cold = self.has("cold");
            self.sign(":")?;
            let block = self.body((number, b.0), params, cold)?;
            f.blocks.push(block);
        }
        if f.blocks.is_empty() {
            return Err(self.wrong_before("a body has at least one block"));
        }
        for (i, t) in self.types.iter().enumerate() {
            match t {
                Some(t) => f.values.push(*t),
                None => return Err(error(self.text, self.mentioned[i], "this value is defined nowhere")),
            }
        }
        for (v, ty, place) in &self.said {
            if f.ty(*v) != *ty {
                return Err(error(self.text, *place, format!("this value is an `{}`, and not an `{ty}`", f.ty(*v))));
            }
        }
        // Numbers in the text may have gaps, or not follow the order.
        f.renumber();
        Ok(f)
    }

    fn body(&mut self, (function, block): (u32, u32), params: Vec<Value>, cold: bool) -> Parsed<BlockData> {
        let mut insts = Vec::new();
        loop {
            let place = self.tokens[self.at].1;
            if let Some(end) = self.end()? {
                self.places.offsets.insert((function, Some(block), None), place);
                return Ok(BlockData { params, insts, end, at: self.loc()?, cold });
            }
            self.places.offsets.insert((function, Some(block), Some(insts.len())), place);
            let mut names = Vec::new();
            if matches!(self.peek(), Token::Word(w) if Self::numbered(w, 'v').is_some()) {
                loop {
                    let place = self.tokens[self.at].1;
                    names.push((self.value()?, place));
                    if !self.takes(",") {
                        break;
                    }
                }
                self.sign("=")?;
            }
            let start = self.at;
            let (op, types) = self.op()?;
            if names.len() != types.len() {
                return Err(error(self.text, self.tokens[start].1, format!("this gives {} results, and {} are named", types.len(), names.len())));
            }
            for ((v, place), ty) in names.iter().zip(types) {
                self.define(*v, ty, *place)?;
            }
            insts.push(Inst { results: names.into_iter().map(|n| n.0).collect(), op, at: self.loc()? });
        }
    }

    fn end(&mut self) -> Parsed<Option<End>> {
        Ok(Some(if self.has("jump") {
            End::Jump(self.target()?)
        } else if self.has("br") {
            let c = self.value()?;
            self.sign(",")?;
            let a = self.target()?;
            self.sign(",")?;
            let b = self.target()?;
            let likely = if self.has("likely") { Some(true) } else if self.has("unlikely") { Some(false) } else { None };
            End::Branch(c, a, b, likely)
        } else if self.has("switch") {
            let ty = self.ty()?;
            let v = self.typed(ty)?;
            self.sign(",")?;
            let other = self.target()?;
            self.sign("[")?;
            let cases = self.list("]", |p| {
                let c = p.int(ty)?;
                p.sign(":")?;
                Ok((c, p.target()?))
            })?;
            End::Switch(v, cases, other)
        } else if self.has("return") {
            let mut v = Vec::new();
            if matches!(self.peek(), Token::Word(w) if Self::numbered(w, 'v').is_some()) {
                v.push(self.value()?);
                while self.takes(",") {
                    v.push(self.value()?);
                }
            }
            End::Return(v)
        } else if self.has("trap") {
            End::Trap
        } else if self.has("unreachable") {
            End::Unreachable
        } else {
            return Ok(None);
        }))
    }

    /// A number of an integer type or a pointer, by its low bits.
    fn int(&mut self, ty: Type) -> Parsed<u128> {
        let Token::Number(n) = self.peek().clone() else { return self.expected("a number") };
        let bits = ty.bits().min(128);
        let v = if let Some(h) = n.strip_prefix("0x") {
            u128::from_str_radix(h, 16).ok().filter(|v| bits == 128 || v >> bits == 0)
        } else if n.starts_with('-') {
            n.parse::<i128>().ok().filter(|v| bits == 128 || *v >= -(1 << (bits - 1))).map(|v| if bits == 128 { v as u128 } else { v as u128 & ((1 << bits) - 1) })
        } else {
            n.parse::<u128>().ok().filter(|v| bits == 128 || v >> bits == 0)
        };
        let v = v.ok_or_else(|| self.wrong(format!("no `{ty}` is {n}")))?;
        self.at += 1;
        Ok(v)
    }
    fn float(&mut self, ty: Type) -> Parsed<u64> {
        let Token::Number(n) = self.peek().clone() else { return self.expected("a number") };
        let v = match n.strip_prefix("0x") {
            Some(h) => u64::from_str_radix(h, 16).ok().filter(|v| ty == Type::F64 || v >> 32 == 0),
            None if ty == Type::F32 => n.parse::<f32>().ok().map(|v| v.to_bits() as u64),
            None => n.parse::<f64>().ok().map(f64::to_bits),
        };
        let v = v.ok_or_else(|| self.wrong("this is no float"))?;
        self.at += 1;
        Ok(v)
    }

    fn address(&mut self) -> Parsed<Address> {
        let base = match self.peek().clone() {
            Token::Symbol(s) => {
                let d = *self.data.get(&s).ok_or_else(|| self.wrong(format!("no data is called `@{s}`")))?;
                self.at += 1;
                Base::Data(d)
            }
            Token::Word(w) if Self::numbered(&w, 's').is_some() => {
                self.at += 1;
                Base::Slot(Slot(Self::numbered(&w, 's').expect("just seen")))
            }
            _ => Base::Value(self.value()?),
        };
        Ok(Address { base, offset: self.plus()? })
    }
    fn access(&mut self, ty: Type, load: bool) -> Parsed<Access> {
        let mut a = Access { written: load, ..Access::aligned(ty.size()) };
        loop {
            if self.has("align") {
                a.align = self.number("an alignment", 1 << 30)? as u32;
            } else if self.has("volatile") {
                a.volatile = true;
            } else if self.has("constant") {
                a.constant = true;
            } else if self.has("range") {
                a.range = Some(self.range()?);
            } else if load && self.has("unwritten") {
                a.written = false;
            } else {
                return Ok(a);
            }
        }
    }
    fn order(&mut self) -> Parsed<Order> {
        let w = self.any_word("an order")?;
        Order::named(&w).ok_or_else(|| self.wrong_before(format!("there is no order `{w}`")))
    }
    fn known_function(&mut self) -> Parsed<Func> {
        let name = self.declared()?;
        self.functions.get(&name).copied().ok_or_else(|| self.wrong_before(format!("no function is called `@{name}`")))
    }
    fn comma(&mut self) -> Parsed<Value> {
        self.sign(",")?;
        self.value()
    }

    /// An operation and the types of its results.
    fn op(&mut self) -> Parsed<(Op, Vec<Type>)> {
        let w = self.any_word("an operation")?;
        if let Some(k) = Unary::named(&w) {
            let t = self.ty()?;
            return Ok((Op::Unary(k, self.typed(t)?), vec![t]));
        }
        if let Some(k) = Binary::named(&w) {
            let t = self.ty()?;
            let a = self.typed(t)?;
            return Ok((Op::Binary(k, a, self.comma()?), vec![t]));
        }
        if let Some(k) = Overflowing::named(&w) {
            let t = self.ty()?;
            let a = self.typed(t)?;
            return Ok((Op::Overflowing(k, a, self.comma()?), vec![t, Type::I8]));
        }
        if let Some(k) = Convert::named(&w) {
            let t = self.ty()?;
            return Ok((Op::Convert(k, self.value()?, t), vec![t]));
        }
        let compared = |t: Type| match t {
            Type::Vector(Lane::F32, n) => Type::Vector(Lane::I32, n),
            Type::Vector(Lane::F64, n) => Type::Vector(Lane::I64, n),
            Type::Vector(..) => t,
            _ => Type::I8,
        };
        if let Some(k) = w.strip_prefix("icmp.").and_then(Compare::named) {
            let t = self.ty()?;
            let a = self.typed(t)?;
            return Ok((Op::Compare(k, a, self.comma()?), vec![compared(t)]));
        }
        if let Some(k) = w.strip_prefix("fcmp.").and_then(FloatCompare::named) {
            let t = self.ty()?;
            let a = self.typed(t)?;
            return Ok((Op::FloatCompare(k, a, self.comma()?), vec![compared(t)]));
        }
        if let Some(k) = w.strip_prefix("atomic.").and_then(Update::named) {
            let t = self.ty()?;
            let a = self.address()?;
            self.sign(",")?;
            let v = self.typed(t)?;
            return Ok((Op::AtomicUpdate(k, a, v, self.order()?), vec![t]));
        }
        Ok(match w.as_str() {
            "int" => {
                let t = self.ty()?;
                (Op::Int(t, self.int(t)?), vec![t])
            }
            "float" => {
                let t = self.ty()?;
                (Op::Float(t, self.float(t)?), vec![t])
            }
            "func" => (Op::Func(self.known_function()?), vec![PTR]),
            "addr" => {
                let a = self.address()?;
                // The address space is that of the base, which may only be known later.
                let t = if let Base::Value(v) = a.base { self.types[v.index()].unwrap_or(PTR) } else { PTR };
                (Op::Address(a), vec![t])
            }
            "offset" => {
                let p = self.value()?;
                let n = self.comma()?;
                self.sign("*")?;
                let stride = self.number("a step", u32::MAX as u64)? as u32;
                (Op::Offset(p, n, stride), vec![self.types[p.index()].unwrap_or(PTR)])
            }
            "select" => {
                let t = self.ty()?;
                let c = self.value()?;
                self.sign(",")?;
                let a = self.typed(t)?;
                (Op::Select(c, a, self.comma()?), vec![t])
            }
            "load" => {
                let t = self.ty()?;
                let a = self.address()?;
                (Op::Load(t, a, self.access(t, true)?), vec![t])
            }
            "store" => {
                let t = self.ty()?;
                let v = self.typed(t)?;
                self.sign(",")?;
                let a = self.address()?;
                (Op::Store(v, a, self.access(t, false)?), vec![])
            }
            "copy" => {
                let (to, from, bytes) = (self.value()?, self.comma()?, self.comma()?);
                self.word("align")?;
                let align = self.number("an alignment", 1 << 30)? as u32;
                (Op::Copy { to, from, bytes, align, overlap: self.has("overlap") }, vec![])
            }
            "fill" => {
                let (to, byte, bytes) = (self.value()?, self.comma()?, self.comma()?);
                self.word("align")?;
                (Op::Fill { to, byte, bytes, align: self.number("an alignment", 1 << 30)? as u32 }, vec![])
            }
            "atomic.load" => {
                let t = self.ty()?;
                let a = self.address()?;
                (Op::AtomicLoad(t, a, self.order()?), vec![t])
            }
            "atomic.store" => {
                let t = self.ty()?;
                let v = self.typed(t)?;
                self.sign(",")?;
                let a = self.address()?;
                (Op::AtomicStore(v, a, self.order()?), vec![])
            }
            "atomic.cas" => {
                let t = self.ty()?;
                let a = self.address()?;
                self.sign(",")?;
                let v = self.typed(t)?;
                let w = self.comma()?;
                let o = self.order()?;
                self.sign(",")?;
                (Op::AtomicExchange(a, v, w, o, self.order()?), vec![t])
            }
            "fence" => {
                let o = self.order()?;
                (Op::Fence(o, self.has("signal")), vec![])
            }
            "pause" => (Op::Pause, vec![]),
            "call" => {
                if let Token::Symbol(_) = self.peek() {
                    let f = self.known_function()?;
                    self.sign("(")?;
                    let args = self.list(")", Self::value)?;
                    let types = self.results_of(f)?;
                    return Ok((Op::Call(Callee::Known(f), args), types));
                }
                let p = self.value()?;
                self.sign("(")?;
                let args = self.list(")", Self::value)?;
                self.word("as")?;
                let s = self.signature()?;
                let types = s.results.iter().map(|r| r.ty).collect();
                (Op::Call(Callee::Pointer(p, Box::new(s)), args), types)
            }
            "splat" => {
                let t = self.ty()?;
                let Type::Vector(l, n) = t else { return Err(self.wrong_before("a vector type is expected here")) };
                (Op::Splat(self.typed(l.of())?, n), vec![t])
            }
            "lane" => {
                let a = self.value()?;
                self.sign(",")?;
                let i = self.number("a lane", 63)? as u8;
                (Op::Lane(a, i), vec![self.known(a)?.lane()])
            }
            "with.lane" => {
                let a = self.value()?;
                self.sign(",")?;
                let i = self.number("a lane", 63)? as u8;
                let t = self.known(a)?;
                (Op::WithLane(a, i, self.comma()?), vec![t])
            }
            "shuffle" => {
                let a = self.value()?;
                let t = self.known(a)?;
                let b = self.comma()?;
                self.sign("[")?;
                let lanes = self.list("]", |p| Ok(p.number("a lane", 127)? as u8))?;
                let t = if let Type::Vector(l, _) = t { Type::Vector(l, lanes.len() as u8) } else { t };
                (Op::Shuffle(a, b, lanes), vec![t])
            }
            "asm" => {
                let a = self.asm()?;
                let types = a.operands.iter().filter_map(|o| o.output).collect();
                (Op::Asm(Box::new(a)), types)
            }
            _ => return Err(self.wrong_before(format!("there is no operation `{w}`"))),
        })
    }
    /// The type of a vector, which has to be defined above.
    fn known(&self, v: Value) -> Parsed<Type> {
        self.types[v.index()].ok_or_else(|| self.wrong_before("this vector has to be defined above"))
    }
    /// The types of what a function returns, which may be declared further down.
    fn results_of(&mut self, f: Func) -> Parsed<Vec<Type>> {
        let (at, known) = &self.declared[f.index()];
        if let Some(types) = known {
            return Ok(types.clone());
        }
        let at = *at;
        let back = std::mem::replace(&mut self.at, at);
        self.before_parameters(&mut Function::default())?;
        self.params(|p| {
            if matches!(p.peek(), Token::Word(w) if Self::numbered(w, 'v').is_some()) {
                p.at += 1;
                p.sign(":")?;
            }
            p.param()
        })?;
        let types: Vec<Type> = self.results()?.iter().map(|r| r.ty).collect();
        self.at = back;
        self.declared[f.index()].1 = Some(types.clone());
        Ok(types)
    }

    fn asm(&mut self) -> Parsed<Asm> {
        let template = self.utf8()?;
        self.sign("[")?;
        let operands = self.list("]", |p| {
            let register = match p.peek() {
                Token::Text(_) => Register::Named(p.utf8()?),
                Token::Symbol(_) => Register::Symbol(p.symbol()?),
                _ => Register::Class(p.any_word("a register")?),
            };
            let input = if p.has("in") { Some(p.value()?) } else { None };
            let late = p.has("lateout");
            let output = if late || p.has("out") { Some(p.ty()?) } else { None };
            Ok(AsmOperand { register, input, output, late: late || p.has("late") })
        })?;
        let mut o = AsmOptions::default();
        loop {
            if self.has("pure") {
                o.pure = true;
            } else if self.has("nomem") {
                o.no_memory = true;
            } else if self.has("readonly") {
                o.read_only = true;
            } else if self.has("nostack") {
                o.no_stack = true;
            } else if self.has("preserves_flags") {
                o.keeps_flags = true;
            } else if self.has("noreturn") {
                o.no_return = true;
            } else {
                return Ok(Asm { template, operands, options: o });
            }
        }
    }
}
