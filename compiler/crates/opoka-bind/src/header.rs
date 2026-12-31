//! What Clang knows about a header: its declarations, how its structs are laid out, and what its macros stand for.

use crate::types::{self, C};
use crate::Job;
use opoka_target::{Arch, Target};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Where something stands.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Place {
    pub file: String,
    line: u64,
    column: u64,
}

#[derive(Debug)]
pub struct Record {
    id: String,
    /// `struct node`, or where it stands if nothing names it.
    pub key: String,
    /// The same as it was before a typedef gave it a name.
    first_key: String,
    pub is_union: bool,
    /// Its content is there.
    pub complete: bool,
    pub place: Place,
    pub fields: Vec<Field>,
    /// An attribute aligns the whole of it.
    pub aligned: bool,
    pub layout: Option<Layout>,
}

#[derive(Debug)]
pub struct Field {
    pub name: String,
    pub ty: C,
    /// The number of bits, if it is a bit-field.
    pub bits: Option<u64>,
    /// The alignment that an attribute gives it.
    pub align: Option<u64>,
}

/// Sizes in bytes, and offsets in bits.
#[derive(Clone, PartialEq, Debug)]
pub struct Layout {
    pub size: u64,
    pub align: u64,
    pub offsets: Vec<u64>,
}

#[derive(Debug)]
pub struct Enumeration {
    id: String,
    pub key: String,
    /// The type that it is, if the header says one.
    pub under: Option<C>,
    pub constants: Vec<(String, i128)>,
    pub place: Place,
}

#[derive(Debug)]
pub struct Typedef {
    pub name: String,
    pub ty: C,
    pub place: Place,
}

#[derive(Debug)]
pub struct Func {
    pub name: String,
    /// What the linker knows it by.
    pub symbol: String,
    pub ty: C,
    pub params: Vec<String>,
    /// The types of the parameters and of the function as C writes them.
    pub given: Vec<String>,
    pub whole: String,
    pub never_returns: bool,
    /// It only calculates.
    pub pure: bool,
    /// The header has its body, and no library has to.
    pub only_here: bool,
    pub place: Place,
}

#[derive(Debug)]
pub struct Variable {
    pub name: String,
    pub symbol: String,
    pub ty: C,
    pub fixed: bool,
    pub only_here: bool,
    pub place: Place,
}

#[derive(Debug)]
pub enum Constant {
    /// Its type, its value, and whether the header writes it with the base 16.
    Whole(C, i128, bool),
    Float(C, f64),
    /// A pointer with a number of its own, such as `((void *) -1)`.
    Address(C, u64),
    Text(String),
}

#[derive(Debug)]
pub struct Macro {
    pub name: String,
    pub body: String,
    pub has_parameters: bool,
    pub file: String,
    pub means: Meaning,
}

/// What a macro stands for.
#[derive(Default, Debug)]
pub enum Meaning {
    #[default]
    Nothing,
    Value(Constant),
    /// A function or a variable, for which it is another name.
    Name(String),
    /// A type, which is among those of the header.
    Type,
}

/// What a header and those that it includes declare.
#[derive(Default, Debug)]
pub struct Header {
    pub records: Vec<Record>,
    pub enums: Vec<Enumeration>,
    pub typedefs: Vec<Typedef>,
    pub functions: Vec<Func>,
    pub variables: Vec<Variable>,
    pub macros: Vec<Macro>,
    /// The files whose declarations are wanted.
    files: HashSet<String>,
    by_name: HashMap<String, usize>,
    by_typedef: HashMap<String, usize>,
}

/// Types with the same name everywhere, and what they are.
pub fn standard(name: &str) -> Option<&'static str> {
    Some(match name {
        "size_t" | "uintptr_t" => "usize",
        "ssize_t" | "ptrdiff_t" | "intptr_t" => "isize",
        "int8_t" | "__s8" => "i8",
        "uint8_t" | "__u8" | "char8_t" => "u8",
        "int16_t" | "__s16" => "i16",
        "uint16_t" | "__u16" | "char16_t" => "u16",
        "int32_t" | "__s32" => "i32",
        "uint32_t" | "__u32" | "char32_t" => "u32",
        "int64_t" | "__s64" => "i64",
        "uint64_t" | "__u64" => "u64",
        "wchar_t" => "c.WChar",
        _ => return None,
    })
}

impl Record {
    /// How C calls it: `struct node`, or the name of a typedef, which has no `struct` in front.
    fn name(&self) -> &str {
        let of_typedef = self.first_key != self.key;
        self.key.split_once(' ').filter(|_| of_typedef).map_or(&self.key, |x| x.1)
    }
}

impl Header {
    /// What a name of a typedef stands for in the end.
    pub fn resolved(&self, t: &C) -> C {
        resolved(&self.typedefs, &self.by_typedef, t)
    }
    /// Whether something with this name in this file is wanted. What stands in other headers belongs to them.
    pub fn takes(&self, job: &Job, name: &str, file: &str) -> bool {
        self.files.contains(file) && (job.only.is_empty() || job.only.iter().any(|o| name.starts_with(o.as_str())))
    }
    /// Whether the wanted files declare nothing at all.
    fn is_empty(&self) -> bool {
        let places = self.records.iter().filter(|r| r.complete).map(|r| &r.place).chain(self.enums.iter().map(|e| &e.place)).chain(self.typedefs.iter().map(|t| &t.place));
        let mut files = places.chain(self.functions.iter().map(|f| &f.place)).chain(self.variables.iter().map(|v| &v.place)).map(|p| &p.file);
        !files.any(|f| self.files.contains(f)) && !self.macros.iter().any(|m| !m.body.is_empty() && !m.name.starts_with('_') && self.files.contains(&m.file))
    }
    pub fn record(&self, key: &str) -> Option<&Record> {
        self.by_name.get(key).map(|i| &self.records[*i])
    }
    pub fn enumeration(&self, key: &str) -> Option<&Enumeration> {
        self.enums.iter().find(|e| e.key == key)
    }
    pub fn typedef(&self, name: &str) -> Option<&Typedef> {
        self.by_typedef.get(name).map(|i| &self.typedefs[*i])
    }
}

fn resolved(typedefs: &[Typedef], by_name: &HashMap<String, usize>, t: &C) -> C {
    let mut t = t.clone();
    for _ in 0..100 {
        let C::Named(n) = &t else { break };
        match by_name.get(n).filter(|_| standard(n).is_none()) {
            Some(i) => t = typedefs[*i].ty.clone(),
            None => break,
        }
    }
    t
}

/// How a type without a name is found again: by where it stands. Clang writes the same place in several ways.
pub fn key(name: &str) -> String {
    match name.rsplit_once(" at ") {
        Some((_, at)) if name.contains('(') => format!("@{}", at.trim_end_matches(')')),
        _ => name.into(),
    }
}

/// Clang, ready for a file of C.
fn clang(job: &Job) -> Command {
    let mut c = Command::new(opoka_codegen_llvm::compiler());
    c.args(["-x", "c", "-w", "-fsyntax-only", "-ferror-limit=0"]);
    if job.target != Target::host() {
        c.arg(format!("--target={}", job.target.triple));
        // Where the headers for that machine are, if this system has them.
        let place = match job.target.arch {
            Arch::X86_64 => "/usr/x86_64-linux-gnu/include",
            Arch::Aarch64 => "/usr/aarch64-linux-gnu/include",
            Arch::Wasm64 => "",
        };
        if job.target.hosted() && Path::new(place).is_dir() {
            c.arg(format!("-isystem{place}"));
        }
    }
    c.args(&job.options);
    c
}

/// What Clang writes about a text, and what it complains about.
fn ask(job: &Job, text: &str, options: &[&str]) -> Result<(String, String, bool), String> {
    let program = opoka_codegen_llvm::compiler();
    let mut c = clang(job);
    c.args(options).arg("-").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| format!("reading a header needs Clang, and `{program}` cannot run: {e}"))?;
    let mut input = child.stdin.take().expect("it was asked for");
    let text = text.to_string();
    // Clang reads all of it before it writes much, but nothing promises that.
    let writer = std::thread::spawn(move || std::io::Write::write_all(&mut input, text.as_bytes()));
    let done = child.wait_with_output().map_err(|e| format!("cannot run `{program}`: {e}"))?;
    let _ = writer.join();
    let shown = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    Ok((shown(&done.stdout), shown(&done.stderr), done.status.success()))
}

/// Where a file or a directory is that has been given as a path.
pub fn place(path: &Path, what: fn(&Path) -> bool) -> Option<PathBuf> {
    let p = std::fs::canonicalize(path).ok().filter(|p| what(p))?;
    // Windows begins such paths in a way that not every program takes.
    let short = p.to_str().and_then(|s| s.strip_prefix(r"\\?\")).filter(|s| !s.starts_with("UNC")).map(PathBuf::from);
    Some(short.unwrap_or(p))
}

/// The lines that include the headers of a job, with the paths of those that were given as paths. Names such as
/// `zlib.h` are for the compiler to find.
pub fn beginning(job: &Job, shown: impl Fn(&Path) -> String) -> String {
    let line = |h: &String| match place(Path::new(h), Path::is_file) {
        Some(p) => format!("#include \"{}\"\n", shown(&p)),
        None => format!("#include <{h}>\n"),
    };
    job.headers.iter().map(line).collect()
}

/// Reads the headers of a job.
pub fn read(job: &Job) -> Result<Header, String> {
    let text = beginning(job, |p| p.display().to_string());
    let (tree, problems, right) = ask(job, &text, &["-Xclang", "-ast-dump=json"])?;
    if !right {
        return Err(format!("Clang does not take the header:\n{}", problems.trim_end()));
    }
    let tree: Value = serde_json::from_str(&tree).map_err(|e| format!("Clang's description of the header cannot be read: {e}"))?;
    let mut r = Reader::default();
    r.node(&tree, None, 0);
    let mut header = r.out;
    drop(tree);
    // Clang writes a layout when something needs it. (It can also write all of them, but then it calculates them
    // before it has read the attributes that stand behind a type, and is wrong about those types from there on.)
    let mut asked = text.clone();
    let named = header.records.iter().filter(|r| r.complete && !r.key.starts_with('@')).map(|r| r.name());
    for (i, name) in named.chain(header.variables.iter().map(|v| v.name.as_str())).enumerate() {
        asked += &format!("enum {{ opoka_size_{i} = sizeof({name}) }};\n");
    }
    let (layouts, ..) = ask(job, &asked, &["-Xclang", "-fdump-record-layouts-simple"])?;
    let layouts = read_layouts(&layouts);
    for (i, r) in header.records.iter_mut().enumerate() {
        r.layout = layouts.get(r.name()).cloned();
        // A declaration without content does not hide the one that has it.
        if r.complete || !header.by_name.contains_key(&r.key) {
            header.by_name.insert(r.key.clone(), i);
        }
    }
    header.by_typedef = header.typedefs.iter().enumerate().map(|(i, t)| (t.name.clone(), i)).collect();
    let (defined, ..) = ask(job, &text, &["-E", "-dD"])?;
    let includes = includes(&defined);
    header.files = own_files(job, &includes);
    header.macros = read_macros(&defined);
    if header.is_empty() {
        // It only includes others, so these are meant.
        let more: Vec<String> = includes.iter().filter(|x| x.0.as_ref().is_some_and(|a| header.files.contains(a))).map(|x| x.1.clone()).collect();
        header.files.extend(more);
    }
    evaluate(job, &text, &mut header)?;
    Ok(header)
}

#[derive(Default)]
struct Reader {
    out: Header,
    /// Clang says a file and a line only where they change.
    at: Place,
}

impl Reader {
    fn place(&mut self, loc: &Value) -> Place {
        let mut last = loc;
        for part in ["spellingLoc", "expansionLoc"].iter().filter_map(|p| loc.get(p)) {
            self.step(part);
            last = part;
        }
        if last == loc {
            self.step(loc);
        }
        Place { column: last["col"].as_u64().unwrap_or(0), ..self.at.clone() }
    }
    fn step(&mut self, loc: &Value) {
        if let Some(f) = loc["file"].as_str() {
            self.at.file = f.into();
        }
        if let Some(l) = loc["line"].as_u64() {
            self.at.line = l;
        }
    }

    fn node(&mut self, n: &Value, parent: Option<Parent>, depth: usize) {
        let place = self.place(&n["loc"]);
        self.place(&n["range"]["begin"]);
        self.place(&n["range"]["end"]);
        let text = |f: &str| n[f].as_str().unwrap_or("").to_string();
        let ty = || types::read(n["type"]["qualType"].as_str().unwrap_or(""));
        let here = || format!("@{}:{}:{}", place.file, place.line, place.column);
        let inner = || n["inner"].as_array().map_or(&[][..], |v| v);
        let has = |kind: &str| inner().iter().any(|x| x["kind"] == kind);
        let mut mine = None;
        let hidden = n["isImplicit"] == true || n["isInvalid"] == true;
        match n["kind"].as_str().unwrap_or("") {
            "RecordDecl" => {
                let key = if text("name").is_empty() { here() } else { format!("{} {}", text("tagUsed"), text("name")) };
                mine = Some(Parent::Record(self.out.records.len()));
                self.out.records.push(Record { id: text("id"), first_key: key.clone(), key, is_union: n["tagUsed"] == "union", complete: n["completeDefinition"] == true, place: place.clone(), fields: Vec::new(), aligned: has("AlignedAttr"), layout: None });
            }
            "FieldDecl" => if let Some(Parent::Record(r)) = parent {
                let bits = (n["isBitfield"] == true).then(|| inner().first().and_then(value).unwrap_or(0) as u64);
                let align = inner().iter().find(|x| x["kind"] == "AlignedAttr").and_then(value).map(|v| v as u64);
                self.out.records[r].fields.push(Field { name: text("name"), ty: ty(), bits, align });
            },
            "EnumDecl" => {
                let key = if text("name").is_empty() { here() } else { format!("enum {}", text("name")) };
                mine = Some(Parent::Enum(self.out.enums.len()));
                let under = n["fixedUnderlyingType"]["qualType"].as_str().map(types::read);
                self.out.enums.push(Enumeration { id: text("id"), key, under, constants: Vec::new(), place: place.clone() });
            }
            "EnumConstantDecl" => if let Some(Parent::Enum(e)) = parent {
                let list = &mut self.out.enums[e].constants;
                let next = list.last().map_or(0, |c: &(String, i128)| c.1 + 1);
                list.push((text("name"), inner().first().and_then(value).unwrap_or(next)));
            },
            "TypedefDecl" if depth == 1 => {
                // A type without a name gets this one.
                let owned = inner().first().map_or(&Value::Null, |x| &x["ownedTagDecl"]);
                if owned["name"] == "" {
                    let id = owned["id"].as_str().unwrap_or("-");
                    if let Some(r) = self.out.records.iter_mut().find(|r| r.id == id) {
                        r.key = format!("{} {}", if r.is_union { "union" } else { "struct" }, text("name"));
                    }
                    if let Some(e) = self.out.enums.iter_mut().find(|e| e.id == id) {
                        e.key = format!("enum {}", text("name"));
                    }
                }
                if !hidden {
                    self.out.typedefs.push(Typedef { name: text("name"), ty: ty(), place: place.clone() });
                }
            }
            "FunctionDecl" if depth == 1 && !hidden => {
                let list = |of: &dyn Fn(&Value) -> Option<String>| inner().iter().filter(|x| x["kind"] == "ParmVarDecl").map(|p| of(p).unwrap_or_default()).collect();
                let params = list(&|p| p["name"].as_str().map(String::from));
                let given = list(&|p| p["type"]["qualType"].as_str().map(String::from));
                let f = Func {
                    name: text("name"),
                    symbol: n["mangledName"].as_str().unwrap_or("").trim_start_matches('\u{1}').to_string(),
                    ty: ty(),
                    params,
                    given,
                    whole: n["type"]["qualType"].as_str().unwrap_or("").into(),
                    never_returns: has("NoReturnAttr") || has("C11NoReturnAttr") || n["type"]["qualType"].as_str().is_some_and(|t| t.ends_with("__attribute__((noreturn))")),
                    pure: has("ConstAttr") || has("PureAttr"),
                    only_here: n["storageClass"] == "static" || n["inline"] == true,
                    place: place.clone(),
                };
                self.out.functions.push(f);
            }
            "VarDecl" if depth == 1 && !hidden => {
                let shown = n["type"]["qualType"].as_str().unwrap_or("");
                // `const int`, `char *const` and `char *const[3]`, but not `const char *`.
                let shown = shown.split('[').next().unwrap_or("");
                let fixed = shown.ends_with("const") || shown.starts_with("const ") && !shown.contains('*');
                let v = Variable { name: text("name"), symbol: text("mangledName"), ty: ty(), fixed, only_here: n["storageClass"] != "extern", place: place.clone() };
                self.out.variables.push(v);
            }
            _ => {}
        }
        for x in inner() {
            self.node(x, mine, depth + 1);
        }
    }
}

#[derive(Clone, Copy)]
enum Parent {
    Record(usize),
    Enum(usize),
}

/// The value that Clang has calculated for an expression, which can stand behind a conversion.
fn value(n: &Value) -> Option<i128> {
    if n["kind"] == "ConstantExpr" {
        return n["value"].as_str()?.parse().ok();
    }
    value(n["inner"].as_array()?.first()?)
}

/// Reads the blocks that `-fdump-record-layouts-simple` writes.
fn read_layouts(text: &str) -> HashMap<String, Layout> {
    let mut out = HashMap::new();
    for block in text.split("*** Dumping AST Record Layout").skip(1) {
        let line = |name: &str| block.lines().find_map(|l| l.trim_start().strip_prefix(name));
        let number = |name: &str| line(name)?.trim().parse::<u64>().ok();
        let (Some(name), Some(size), Some(align), Some(offsets)) = (line("Type: "), number("Size:"), number("Alignment:"), line("FieldOffsets: [")) else { continue };
        let offsets = offsets.trim_end_matches(['>', ']']).split(',').filter_map(|x| x.trim().parse().ok()).collect();
        out.insert(key(name.trim()), Layout { size: size / 8, align: align / 8, offsets });
    }
    out
}

/// The line and the file that a mark of the preprocessor names, and whether the file starts there.
fn mark(line: &str) -> Option<(String, bool)> {
    let (name, flags) = line.strip_prefix("# ")?.split_once('"')?.1.split_once('"')?;
    Some((name.replace("\\\\", "\\"), flags.split_whitespace().next() == Some("1")))
}

/// Which file includes which, in the order in which the preprocessor meets them. The first ones are included by nothing.
fn includes(text: &str) -> Vec<(Option<String>, String)> {
    let (mut out, mut stack): (Vec<(Option<String>, String)>, Vec<String>) = (Vec::new(), Vec::new());
    for (file, starts) in text.lines().filter_map(mark) {
        if !starts {
            // Back in one of the files around it.
            while stack.last().is_some_and(|f| *f != file) {
                stack.pop();
            }
            if stack.is_empty() {
                stack.push(file);
            }
            continue;
        }
        let around = stack.last().filter(|f| !f.starts_with('<')).cloned();
        if !file.starts_with('<') {
            out.push((around, file.clone()));
        }
        stack.push(file);
    }
    out
}

/// The files that belong to the headers that were asked for: these themselves, and those files of the same library that
/// they include. Declarations of others are made only where something needs them.
fn own_files(job: &Job, includes: &[(Option<String>, String)]) -> HashSet<String> {
    let roots: Vec<&Path> = includes.iter().filter(|x| x.0.is_none()).map(|x| Path::new(&x.1)).collect();
    let mut own: HashSet<String> = roots.iter().map(|r| r.display().to_string()).collect();
    let name = |p: &Path| p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
    // Directories that belong to no library in particular.
    let given = |d: &Path| job.options.iter().any(|o| Path::new(o.trim_start_matches("-I").trim_start_matches("-isystem")) == d);
    let shared = |d: &Path| matches!(name(d).as_str(), "include" | "sys" | "net" | "netinet" | "arpa" | "rpc" | "scsi" | "protocols" | "") || name(d).contains("-linux-") || given(d);
    let of_library = |file: &Path| {
        roots.iter().any(|r| {
            let (Some(at), Some(place)) = (file.parent(), r.parent()) else { return false };
            // `glib/gtypes.h` belongs to `glib.h`, and `openssl/bio.h` to `openssl/ssl.h`.
            r.file_stem().is_some_and(|stem| at.ends_with(stem)) || !shared(place) && at.starts_with(place)
        })
    };
    for (around, file) in includes {
        let Some(around) = around.as_ref().filter(|a| own.contains(*a)) else { continue };
        let path = Path::new(file);
        // Parts that the C library and Linux keep apart, and the file of the same name that stands behind another one.
        let part = path.components().any(|c| matches!(c.as_os_str().to_str(), Some("bits" | "asm" | "asm-generic" | "linux"))) || name(path) == name(Path::new(around));
        let quoted = || {
            let text = std::fs::read(around).unwrap_or_default();
            let place = Path::new(around).parent().unwrap_or(Path::new(""));
            let same = |n: &str| std::fs::canonicalize(place.join(n)).is_ok_and(|p| std::fs::canonicalize(path).is_ok_and(|q| p == q));
            String::from_utf8_lossy(&text).lines().any(|l| {
                let quoted = || l.trim_start().strip_prefix('#')?.trim_start().strip_prefix("include")?.trim_start().strip_prefix('"')?.split_once('"');
                quoted().is_some_and(|x| same(x.0))
            })
        };
        if part || of_library(path) || quoted() {
            own.insert(file.clone());
        }
    }
    own
}

/// Reads what the preprocessor writes with `-dD`: the macros, and marks that say where they are.
fn read_macros(text: &str) -> Vec<Macro> {
    let (mut out, mut file): (Vec<Macro>, String) = (Vec::new(), String::new());
    for line in text.lines() {
        if let Some((name, _)) = mark(line) {
            file = name;
        } else if let Some(name) = line.strip_prefix("#undef ") {
            out.retain(|m| m.name != name.trim());
        } else if let Some(m) = line.strip_prefix("#define ") {
            let end = m.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(m.len());
            let (name, rest) = m.split_at(end);
            out.retain(|m| m.name != name);
            out.push(Macro { name: name.into(), body: rest.trim().into(), has_parameters: rest.starts_with('('), file: file.clone(), means: Meaning::Nothing });
        }
    }
    out
}

/// Whether a macro can stand for a value: names, numbers and operators, and brackets that belong together.
fn is_expression(body: &str) -> bool {
    let mut depth = 0i32;
    let mut quoted = None;
    let mut before = ' ';
    for c in body.chars() {
        match quoted {
            Some(q) => {
                if c == q && before != '\\' {
                    quoted = None;
                }
                before = if before == '\\' && c == '\\' { ' ' } else { c };
                continue;
            }
            None if c == '"' || c == '\'' => quoted = Some(c),
            None if matches!(c, '{' | '}' | ';' | '#' | '@' | '`') => return false,
            None => depth += (c == '(') as i32 - (c == ')') as i32,
        }
        before = c;
        if depth < 0 {
            return false;
        }
    }
    depth == 0 && quoted.is_none() && !body.is_empty()
}

/// Lets Clang calculate what macros stand for: a value, a function or a variable, or a type. Each question has a line
/// of its own, and those that Clang does not take have no answer.
fn evaluate(job: &Job, text: &str, header: &mut Header) -> Result<(), String> {
    let wanted = |m: &Macro| !m.has_parameters && m.body != m.name && header.takes(job, &m.name, &m.file) && is_expression(&m.body);
    let mut c = text.to_string();
    let first = text.lines().count() + 1;
    let mut asked: Vec<(usize, Question)> = Vec::new();
    for (i, m) in header.macros.iter().enumerate().filter(|m| wanted(m.1)) {
        for q in Question::ALL {
            c += &q.line(&m.name, &format!("{ANSWER}{}", first + asked.len()));
            asked.push((i, q));
        }
    }
    if asked.is_empty() {
        return Ok(());
    }
    let (tree, problems, _) = ask(job, &c, &["-Xclang", "-ast-dump=json"])?;
    let tree: Value = serde_json::from_str(&tree).map_err(|e| format!("Clang's description of the macros cannot be read: {e}"))?;
    let refused: HashSet<usize> = problems.lines().filter(|l| l.contains(" error: ")).filter_map(|l| l.strip_prefix("<stdin>:")?.split(':').next()?.parse().ok()).collect();
    // The questions are the last things in the file, and the answers have their numbers.
    let mut answers: HashMap<(usize, Question), &Value> = HashMap::new();
    for n in tree["inner"].as_array().into_iter().flatten() {
        // An enum has no name, but its constant does.
        let named = if n["kind"] == "EnumDecl" { &n["inner"][0] } else { n };
        let number = named["name"].as_str().and_then(|n| n.strip_prefix(ANSWER)).and_then(|n| n.parse::<usize>().ok());
        if let Some(number) = number.filter(|n| *n >= first && !refused.contains(n)) && let Some(q) = asked.get(number - first) {
            answers.insert(*q, named);
        }
    }
    let mut types = Vec::new();
    for (i, m) in header.macros.iter_mut().enumerate() {
        let mut answer = |q| answers.remove(&(i, q));
        let whole = |n: Option<&Value>| value(n?["inner"].as_array()?.first()?);
        if answer(Question::IsType).is_some() {
            // The name that it has in the header is the better one.
            if let Some(t) = answer(Question::Alias).and_then(|n| n["type"]["qualType"].as_str()) {
                types.push((m.name.clone(), types::read(t), m.file.clone()));
                m.means = Meaning::Type;
            }
            continue;
        }
        if let Some(name) = answer(Question::Name).and_then(|n| refers(n["inner"].as_array()?.first()?)) {
            m.means = Meaning::Name(name);
            continue;
        }
        let Some(ty) = answer(Question::Type).and_then(measured) else { continue };
        // With the name that the header has for the type, such as `size_t`, if it has one.
        let known = |t: &C| !matches!(t, C::Named(n) if standard(n).is_none() && !header.by_typedef.contains_key(n));
        let Some(kind) = ["qualType", "desugaredQualType"].iter().filter_map(|k| ty[k].as_str()).map(types::read).find(known) else { continue };
        let body = m.body.trim_matches(['(', ')', ' ']);
        let found = match (&kind, resolved(&header.typedefs, &header.by_typedef, &kind)) {
            (_, C::Pointer { .. }) => whole(answer(Question::Address)).map(|a| Constant::Address(kind.clone(), a as u64)),
            (C::Array(..), _) => answer(Question::Text).and_then(literal).map(Constant::Text),
            (C::Number("f32" | "f64"), _) => body.trim_end_matches(['f', 'F', 'l', 'L']).parse().ok().map(|x| Constant::Float(kind.clone(), x)),
            (C::Number(_) | C::Named(_), _) => whole(answer(Question::Value)).map(|v| Constant::Whole(kind.clone(), v, body.starts_with("0x") || body.starts_with("0X"))),
            _ => None,
        };
        m.means = found.map_or(Meaning::Nothing, Meaning::Value);
    }
    for (name, ty, file) in types {
        if !header.by_typedef.contains_key(&name) {
            header.by_typedef.insert(name.clone(), header.typedefs.len());
            header.typedefs.push(Typedef { name, ty, place: Place { file, ..Place::default() } });
        }
    }
    Ok(())
}

/// What the names begin with that answers have. The line follows.
const ANSWER: &str = "opoka_line_";

/// What is asked about a macro.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Question {
    Type,
    Value,
    Text,
    Address,
    Name,
    IsType,
    Alias,
}

impl Question {
    const ALL: [Question; 7] = [Question::Type, Question::Value, Question::Text, Question::Address, Question::Name, Question::IsType, Question::Alias];

    fn line(self, m: &str, name: &str) -> String {
        match self {
            Question::Type => format!("enum {{ {name} = sizeof({m}) }};\n"),
            Question::Value => format!("enum {{ {name} = ({m}) }};\n"),
            Question::Text => format!("static const char {name}[] = {m};\n"),
            Question::Address => format!("enum {{ {name} = (__UINTPTR_TYPE__)({m}) }};\n"),
            // Only what has a place has an address.
            Question::Name => format!("static const void *const {name} = &{m};\n"),
            Question::IsType => format!("enum {{ {name} = __builtin_types_compatible_p({m}, int) }};\n"),
            Question::Alias => format!("typedef {m} {name};\n"),
        }
    }
}

/// The type of what is in the brackets of a `sizeof`.
fn measured(n: &Value) -> Option<&Value> {
    let inner = n["inner"].as_array()?.first()?;
    if n["kind"] == "UnaryExprOrTypeTraitExpr" { Some(&inner["type"]) } else { measured(inner) }
}

/// The text of a string: `(char[4]) "abc"`.
fn literal(n: &Value) -> Option<String> {
    match n["kind"] == "StringLiteral" {
        true => n["value"].as_str().map(String::from),
        false => literal(n["inner"].as_array()?.first()?),
    }
}

/// The function or the variable whose address an expression is, and nothing more.
fn refers(n: &Value) -> Option<String> {
    match n["kind"].as_str()? {
        "DeclRefExpr" => n["referencedDecl"]["name"].as_str().map(String::from),
        "ImplicitCastExpr" | "ParenExpr" => refers(n["inner"].as_array()?.first()?),
        "UnaryOperator" if n["opcode"] == "&" => refers(n["inner"].as_array()?.first()?),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_can_be_a_value() {
        for (body, want) in [("10", true), ("(1u << 3)", true), ("\"a;{\\\"\" \"b\"", true), ("')'", true), ("extern \"C\" {", false), ("(a", false), ("a)", false), ("do { } while (0)", false), ("", false), ("\"open", false)] {
            assert_eq!(is_expression(body), want, "{body}");
        }
    }

    #[test]
    fn files_of_a_library_belong_together() {
        let text = "# 1 \"<stdin>\"\n# 1 \"<built-in>\" 1\n# 1 \"<command line>\" 1\n# 1 \"<stdin>\" 2\n# 1 \"/u/include/a/ssl.h\" 1 3\n# 1 \"/u/include/a/bio.h\" 1 3\n\
                    # 1 \"/u/include/stdio.h\" 1 3\n# 1 \"/u/include/bits/x.h\" 1 3\n# 5 \"/u/include/stdio.h\" 2 3\n# 9 \"/u/include/a/bio.h\" 2 3\n# 3 \"/u/include/a/ssl.h\" 2 3\n\
                    # 2 \"<stdin>\" 2\n# 1 \"/u/include/glib.h\" 1 3\n# 1 \"/u/include/glib/types.h\" 1 3\n# 1 \"/u/include/sys/glib.h\" 1 3\n# 1 \"/u/include/sys/types.h\" 1 3\n";
        let found = includes(text);
        assert_eq!(found.iter().map(|x| x.0.is_none()).collect::<Vec<_>>(), [true, false, false, false, true, false, false, false], "{found:?}");
        let job = Job { headers: Vec::new(), only: Vec::new(), options: Vec::new(), target: Target::host(), effects: String::new(), effects_of: Vec::new(), wraps: None };
        let mut own: Vec<String> = own_files(&job, &found).into_iter().collect();
        own.sort();
        assert_eq!(own, ["/u/include/a/bio.h", "/u/include/a/ssl.h", "/u/include/glib.h", "/u/include/glib/types.h"]);
    }

    #[test]
    fn layouts_and_macros_are_read() {
        let text = "\n*** Dumping AST Record Layout\nType: struct outer::(unnamed at a.h:14:51)\n\nLayout: <ASTRecordLayout\n  Size:32\n  DataSize:32\n  Alignment:16\n  FieldOffsets: [0, 16]>\n";
        assert_eq!(read_layouts(text)["@a.h:14:51"], Layout { size: 4, align: 2, offsets: vec![0, 16] });
        let macros = read_macros("# 1 \"a.h\" 1 3 4\n#define A 1\n#define F(x) x\n# 5 \"b.h\"\n#define B\n#undef A\n#define A 2\n");
        let shown: Vec<String> = macros.iter().map(|m| format!("{} {} {} {}", m.name, m.body, m.has_parameters, m.file)).collect();
        assert_eq!(shown, ["F (x) x true a.h", "B  false b.h", "A 2 false b.h"]);
    }
}
