//! The Language Server Protocol, by which editors ask about programs while somebody writes them: problems with their
//! repairs, what a name is and where it comes from, everything that uses it, new names, completion and form.
//!
//! The server reads packages from files, and what is open in the editor counts instead of the file.

mod complete;
mod index;

use opoka_diag::{Diagnostic, Fix, Grade, Lines, Severity};
use opoka_protocol::Workspace;
use opoka_syntax::decl::{decls, name_span, Place as DeclPlace};
use opoka_tree::Span;
use index::{Index, Target};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::Duration;

/// A program that a file belongs to.
pub struct Project {
    pub workspace: Workspace,
    /// The files of the modules that are worked on.
    pub files: BTreeMap<String, PathBuf>,
}

/// What the server gets from outside.
pub struct Outside<'o> {
    /// Finds the package of a file, or makes a program of the file alone.
    pub load: &'o dyn Fn(&Path) -> Result<Project, String>,
    /// A place for the texts of the library, so that an editor can show them.
    pub library: Option<PathBuf>,
}

struct Server<'o> {
    outside: Outside<'o>,
    projects: Vec<Loaded>,
    /// What is open in the editor.
    open: BTreeMap<PathBuf, String>,
    /// Columns count bytes, and not units of UTF-16.
    bytes: bool,
    stopping: bool,
}

struct Loaded {
    project: Project,
    /// Made when it is needed, and forgotten when a text changes.
    index: Option<Index>,
    /// Its problems have to be found again.
    changed: bool,
    found: BTreeMap<String, Vec<Diagnostic>>,
}

type Answer = Result<Value, (i64, String)>;

/// Speaks with one editor until it says goodbye. Returns whether it did so properly.
pub fn serve(input: impl Read + Send + 'static, mut out: impl Write, outside: Outside) -> bool {
    let (send, receive) = channel();
    std::thread::spawn(move || {
        let mut input = std::io::BufReader::new(input);
        while let Some(m) = message(&mut input) {
            if send.send(m).is_err() {
                break;
            }
        }
    });
    let mut s = Server { outside, projects: Vec::new(), open: BTreeMap::new(), bytes: false, stopping: false };
    loop {
        // Problems are looked for when nobody has written for a moment.
        let next = if s.projects.iter().any(|p| p.changed) { receive.recv_timeout(Duration::from_millis(80)) } else { receive.recv().map_err(|_| RecvTimeoutError::Disconnected) };
        let mut say = |v: Value| {
            let text = v.to_string();
            let _ = write!(out, "Content-Length: {}\r\n\r\n{text}", text.len()).and_then(|()| out.flush());
        };
        match next {
            Ok(m) => {
                let method = m["method"].as_str().unwrap_or("").to_string();
                if method == "exit" {
                    return s.stopping;
                }
                let answer = s.handle(&method, &m["params"]);
                if let Some(id) = m.get("id").filter(|_| !method.is_empty()) {
                    say(match answer {
                        Ok(v) => json!({"jsonrpc": "2.0", "id": id, "result": v}),
                        Err((code, message)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}),
                    });
                }
            }
            Err(RecvTimeoutError::Timeout) => s.publish(&mut say),
            Err(RecvTimeoutError::Disconnected) => return false,
        }
    }
}

/// Reads one message, or nothing at the end.
fn message(input: &mut impl BufRead) -> Option<Value> {
    loop {
        let mut length = None;
        loop {
            let mut line = String::new();
            if input.read_line(&mut line).ok()? == 0 {
                return None;
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((name, v)) = line.split_once(':').filter(|x| x.0.eq_ignore_ascii_case("content-length")) {
                let _ = name;
                length = v.trim().parse::<usize>().ok().filter(|n| *n <= opoka_protocol::MAX_MESSAGE);
            }
        }
        let mut bytes = vec![0; length?];
        input.read_exact(&mut bytes).ok()?;
        // What is no message is left out.
        if let Ok(v) = serde_json::from_slice(&bytes) {
            return Some(v);
        }
    }
}

/// The path of a `file:` address.
fn path_of(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let mut bytes = Vec::new();
    let mut b = rest.bytes();
    while let Some(c) = b.next() {
        if c == b'%' {
            let (x, y) = ((b.next()? as char).to_digit(16)?, (b.next()? as char).to_digit(16)?);
            bytes.push((x * 16 + y) as u8);
        } else {
            bytes.push(c);
        }
    }
    let text = String::from_utf8(bytes).ok()?;
    // `/C:/a` on Windows
    let drive = text.len() > 2 && text.as_bytes()[2] == b':';
    Some(if drive { text[1..].into() } else { text.into() })
}

/// Whether two paths are of one file. Windows has two separators, and capital letters make no difference there.
fn same(a: &Path, b: &Path) -> bool {
    let plain = |p: &Path| p.to_string_lossy().replace('\\', "/");
    let (x, y) = (plain(a), plain(b));
    let drive = |s: &str| s.as_bytes().get(1) == Some(&b':');
    a == b || drive(&x) && drive(&y) && x.to_lowercase() == y.to_lowercase()
}

fn uri_of(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let mut out = String::from(if text.starts_with('/') { "file://" } else { "file:///" });
    for b in text.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out += &format!("%{b:02X}"),
        }
    }
    out
}

fn position(lines: &Lines, offset: usize, bytes: bool) -> Value {
    let line = lines.position(offset).0;
    let start = lines.offset(line, 1).unwrap_or(0);
    let before = &lines.text[start..offset];
    json!({"line": line - 1, "character": if bytes { before.len() } else { before.encode_utf16().count() }})
}
fn range(lines: &Lines, start: usize, end: usize, bytes: bool) -> Value {
    json!({"start": position(lines, start, bytes), "end": position(lines, end, bytes)})
}
fn span(lines: &Lines, s: Span, bytes: bool) -> Value {
    range(lines, s.start as usize, s.end as usize, bytes)
}
/// The offset of a position. Behind the end of a line, it is the end of the line.
fn offset(lines: &Lines, p: &Value, bytes: bool) -> usize {
    let (line, character) = (p["line"].as_u64().unwrap_or(0) as usize + 1, p["character"].as_u64().unwrap_or(0) as usize);
    if line > lines.count() {
        return lines.text.len();
    }
    let start = lines.offset(line, 1).unwrap_or(0);
    let text = lines.line(line);
    let mut left = character;
    for (i, c) in text.char_indices() {
        if left == 0 {
            return start + i;
        }
        left = left.saturating_sub(if bytes { c.len_utf8() } else { c.len_utf16() });
    }
    start + text.len()
}

fn code_of(module: &str, text: &str) -> String {
    format!("```opoka\n{}{text}\n```", if module.is_empty() { String::new() } else { format!("// {module}\n") })
}

impl Server<'_> {
    /// The project of a file, and the module that the file is.
    fn find(&mut self, path: &Path) -> Option<(usize, String)> {
        let known = |s: &Self| s.projects.iter().enumerate().find_map(|(i, p)| Some((i, p.project.files.iter().find(|f| f.1 == path)?.0.clone())));
        if let Some(x) = known(self) {
            return Some(x);
        }
        let mut project = (self.outside.load)(path).ok()?;
        for (module, file) in &mut project.files {
            // The editor's way to write a path counts, because it gets it back.
            if let Some((as_open, text)) = self.open.iter().find(|o| same(o.0, file)) {
                file.clone_from(as_open);
                project.workspace.open(module, text.clone());
            } else if same(file, path) {
                *file = path.to_path_buf();
            }
        }
        // A package that has a new file is read again as a whole.
        self.projects.retain(|p| !p.project.files.values().any(|f| project.files.values().any(|g| f == g)));
        self.projects.push(Loaded { project, index: None, changed: true, found: BTreeMap::new() });
        known(self)
    }

    fn document(&mut self, p: &Value) -> Result<(usize, String), (i64, String)> {
        let path = p["textDocument"]["uri"].as_str().and_then(path_of).ok_or((-32602, "this is no address of a file".to_string()))?;
        self.find(&path).ok_or((-32803, format!("{} is no module that can be read", path.display())))
    }
    fn text(&self, i: usize, module: &str) -> &str {
        self.projects[i].project.workspace.modules.get(module).map_or("", |m| m.text.as_str())
    }
    /// A document and a place in it.
    fn place(&mut self, p: &Value) -> Result<(usize, String, usize), (i64, String)> {
        let (i, m) = self.document(p)?;
        let at = offset(&Lines::new(self.text(i, &m)), &p["position"], self.bytes);
        Ok((i, m, at))
    }

    fn index(&mut self, i: usize) -> &Index {
        let l = &mut self.projects[i];
        let ws = &l.project.workspace;
        l.index.get_or_insert_with(|| {
            let own = ws.own();
            opoka_query::with_program(&ws.inputs(), &ws.build.with_tests(true), |p| index::index(p, &own))
        })
    }

    fn set(&mut self, path: PathBuf, text: String) {
        self.open.insert(path.clone(), text.clone());
        if let Some((i, module)) = self.find(&path) {
            let l = &mut self.projects[i];
            if l.project.workspace.modules[&module].text != text {
                l.project.workspace.open(&module, text);
                l.index = None;
            }
            l.changed = true;
        }
    }

    fn handle(&mut self, method: &str, p: &Value) -> Answer {
        let uri = || p["textDocument"]["uri"].as_str().and_then(path_of);
        match method {
            "initialize" => {
                let offers = p["capabilities"]["general"]["positionEncodings"].as_array();
                self.bytes = offers.is_some_and(|l| l.iter().any(|e| e == "utf-8"));
                Ok(json!({
                    "capabilities": {
                        "positionEncoding": if self.bytes { "utf-8" } else { "utf-16" },
                        "textDocumentSync": {"openClose": true, "change": 2, "save": true},
                        "hoverProvider": true,
                        "definitionProvider": true,
                        "referencesProvider": true,
                        "documentHighlightProvider": true,
                        "renameProvider": {"prepareProvider": true},
                        "documentSymbolProvider": true,
                        "workspaceSymbolProvider": true,
                        "documentFormattingProvider": true,
                        "codeActionProvider": {"codeActionKinds": ["quickfix", "source.fixAll"]},
                        "completionProvider": {"triggerCharacters": ["."]},
                    },
                    "serverInfo": {"name": "opc", "version": env!("CARGO_PKG_VERSION")},
                }))
            }
            "shutdown" => {
                self.stopping = true;
                Ok(Value::Null)
            }
            "textDocument/didOpen" => {
                if let (Some(path), Some(text)) = (uri(), p["textDocument"]["text"].as_str()) {
                    self.set(path, text.to_string());
                }
                Ok(Value::Null)
            }
            "textDocument/didChange" => {
                if let Some(path) = uri() {
                    let mut text = self.open.get(&path).cloned().unwrap_or_default();
                    for c in p["contentChanges"].as_array().into_iter().flatten() {
                        let new = c["text"].as_str().unwrap_or("");
                        if c["range"].is_object() {
                            let lines = Lines::new(&text);
                            let (from, to) = (offset(&lines, &c["range"]["start"], self.bytes), offset(&lines, &c["range"]["end"], self.bytes));
                            text = format!("{}{new}{}", &text[..from], &text[to.max(from)..]);
                        } else {
                            text = new.to_string();
                        }
                    }
                    self.set(path, text);
                }
                Ok(Value::Null)
            }
            "textDocument/didClose" => {
                if let Some(path) = uri() {
                    self.open.remove(&path);
                    // The file counts again.
                    if let (Some((i, module)), Ok(text)) = (self.find(&path), std::fs::read_to_string(&path)) {
                        self.projects[i].project.workspace.open(&module, text);
                        (self.projects[i].index, self.projects[i].changed) = (None, true);
                    }
                }
                Ok(Value::Null)
            }
            "textDocument/didSave" | "workspace/didChangeWatchedFiles" => {
                // A manifest or another file may be different now.
                if method != "textDocument/didSave" {
                    self.projects.clear();
                    let all: Vec<PathBuf> = self.open.keys().cloned().collect();
                    all.iter().for_each(|f| drop(self.find(f)));
                }
                Ok(Value::Null)
            }
            "textDocument/hover" => self.hover(p),
            "textDocument/definition" => self.definition(p),
            "textDocument/references" => self.references(p, false),
            "textDocument/documentHighlight" => self.references(p, true),
            "textDocument/prepareRename" => {
                let (i, m, at) = self.place(p)?;
                let bytes = self.bytes;
                let Some(n) = self.index(i).at(&m, at).filter(|n| !matches!(n.target, Target::Module(_))).cloned() else { return Ok(Value::Null) };
                Ok(span(&Lines::new(self.text(i, &m)), n.at, bytes))
            }
            "textDocument/rename" => self.rename(p),
            "textDocument/documentSymbol" => self.symbols(p),
            "workspace/symbol" => self.find_symbols(p["query"].as_str().unwrap_or("")),
            "textDocument/formatting" => {
                let (i, m) = self.document(p)?;
                let text = self.text(i, &m);
                let tree = opoka_syntax::module(text).map_err(|e| (-32803, format!("this does not parse: {e}")))?;
                let new = opoka_syntax::print::print(&tree);
                Ok(if new == text { json!([]) } else { json!([{"range": range(&Lines::new(text), 0, text.len(), self.bytes), "newText": new}]) })
            }
            "textDocument/codeAction" => self.actions(p),
            "textDocument/completion" => self.complete(p),
            _ if method.starts_with("$/") || matches!(method, "initialized" | "") => Ok(Value::Null),
            _ => Err((-32601, format!("there is no method `{method}`"))),
        }
    }

    /// Finds the problems of what has changed and tells them. Where there are none, lints have a say.
    fn publish(&mut self, say: &mut dyn FnMut(Value)) {
        for l in self.projects.iter_mut().filter(|l| l.changed) {
            l.changed = false;
            let ws = &l.project.workspace;
            let own: Vec<&str> = l.project.files.keys().map(String::as_str).collect();
            let mut found = ws.problems(&own);
            if found.values().all(Vec::is_empty) {
                found = ws.lints(&own);
            }
            for (module, file) in &l.project.files {
                let list = found.remove(module).unwrap_or_default();
                let before = l.found.insert(module.clone(), list.clone());
                if before.as_ref().is_some_and(|b| b.is_empty()) && list.is_empty() || before.is_none() && list.is_empty() && !self.open.contains_key(file) {
                    continue;
                }
                let lines = Lines::new(&ws.modules[module].text);
                let shown: Vec<Value> = list.iter().map(|d| shown(d, &lines, self.bytes)).collect();
                say(json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {"uri": uri_of(file), "diagnostics": shown}}));
            }
        }
    }

    fn hover(&mut self, p: &Value) -> Answer {
        let (i, m, at) = self.place(p)?;
        let bytes = self.bytes;
        self.index(i);
        let ix = self.projects[i].index.as_ref().expect("just made");
        let (text, place) = if let Some(n) = ix.at(&m, at) {
            let ty = n.ty.clone().unwrap_or_default();
            let text = match n.target {
                Target::Symbol(k) => {
                    let s = &ix.symbols[k];
                    let more = if ty.is_empty() || s.kind == "field" { String::new() } else { format!("\n\nType: `{ty}`") };
                    format!("{}\n\n{}{more}", code_of(&format!("{} {}", s.kind, s.path), &s.signature), s.about)
                }
                Target::Local(_) => code_of("", &format!("{}: {ty}", &self.projects[i].project.workspace.modules[&m].text[n.at.start as usize..n.at.end as usize])),
                Target::Module(k) => code_of("", &format!("module {}", ix.modules[k])),
            };
            (text, n.at)
        } else {
            // The innermost expression.
            let inner = ix.types.get(&m).and_then(|all| all.iter().filter(|(s, _)| s.start as usize <= at && at < s.end as usize).min_by_key(|(s, _)| s.end - s.start));
            let Some((s, ty)) = inner else { return Ok(Value::Null) };
            (code_of("", ty), *s)
        };
        let lines = Lines::new(self.text(i, &m));
        Ok(json!({"contents": {"kind": "markdown", "value": text.trim()}, "range": span(&lines, place, bytes)}))
    }

    /// Where a module is, as an address and its text.
    fn source(&self, i: usize, module: &str) -> Option<(String, String)> {
        let project = &self.projects[i].project;
        if let Some(m) = project.workspace.modules.get(module) {
            let file = project.files.get(module).cloned().or_else(|| project.workspace.others.get(module).and_then(|f| std::path::absolute(f).ok()))?;
            return Some((uri_of(&file), m.text.clone()));
        }
        let text = opoka_library::MODULES.iter().find(|m| m.0 == module)?.1;
        let file = self.outside.library.as_ref()?.join(format!("{}.op", module.replace('.', "/")));
        if !std::fs::read_to_string(&file).is_ok_and(|t| t == text) {
            std::fs::create_dir_all(file.parent()?).and_then(|()| std::fs::write(&file, text)).ok()?;
        }
        Some((uri_of(&file), text.to_string()))
    }

    fn definition(&mut self, p: &Value) -> Answer {
        let (i, m, at) = self.place(p)?;
        let bytes = self.bytes;
        let ix = self.index(i);
        let Some(n) = ix.at(&m, at) else { return Ok(Value::Null) };
        let (module, place) = match n.target {
            Target::Local(at) => (m.clone(), at),
            Target::Symbol(k) => (ix.symbols[k].module.clone(), ix.symbols[k].at),
            Target::Module(k) => (ix.modules[k].clone(), Span { start: 0, end: 0 }),
        };
        let Some((uri, text)) = self.source(i, &module) else { return Ok(Value::Null) };
        Ok(json!({"uri": uri, "range": span(&Lines::new(&text), place, bytes)}))
    }

    /// Every place with the name that stands at one.
    fn uses(&mut self, i: usize, m: &str, at: usize) -> Option<(Target, Vec<(String, Span)>)> {
        let ix = self.index(i);
        let n = ix.at(m, at)?;
        Some((n.target, ix.all_of(m, n.target).into_iter().map(|(m, s)| (m.to_string(), s)).collect()))
    }

    fn references(&mut self, p: &Value, here: bool) -> Answer {
        let (i, m, at) = self.place(p)?;
        let Some((_, all)) = self.uses(i, &m, at) else { return Ok(Value::Null) };
        let files = &self.projects[i].project.files;
        Ok(all.iter().filter(|x| !here || x.0 == m).filter_map(|(module, s)| {
            let place = span(&Lines::new(self.text(i, module)), *s, self.bytes);
            Some(if here { json!({"range": place}) } else { json!({"uri": uri_of(files.get(module)?), "range": place}) })
        }).collect())
    }

    fn rename(&mut self, p: &Value) -> Answer {
        let (i, m, at) = self.place(p)?;
        let new = p["newName"].as_str().unwrap_or("").to_string();
        let no = |why: String| Err((-32803, why));
        let Some((target, all)) = self.uses(i, &m, at) else { return no("there is no name here".into()) };
        if let Target::Symbol(k) = target {
            let module = self.index(i).symbols[k].module.clone();
            if !self.projects[i].project.files.contains_key(&module) {
                return no("this name belongs to another package".into());
            }
        } else if let Target::Module(_) = target {
            return no("a module has the name of its file".into());
        }
        let mut by_module: BTreeMap<String, BTreeSet<(u32, u32)>> = BTreeMap::new();
        for (m, s) in all {
            by_module.entry(m).or_default().insert((s.start, s.end));
        }
        // The new name is tried first: it may hide another one, or be no name at all.
        let ws = &mut self.projects[i].project.workspace;
        let names: Vec<String> = ws.modules.keys().cloned().collect();
        let count = |ws: &Workspace| ws.problems(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let before: usize = count(ws).values().map(Vec::len).sum();
        let old: Vec<(String, String)> = by_module.keys().map(|m| (m.clone(), ws.modules[m].text.clone())).collect();
        for (m, text) in &old {
            let replace = by_module[m].iter().map(|(a, b)| opoka_diag::Replacement { start: *a as usize, end: *b as usize, text: new.clone() }).collect();
            ws.open(m, Fix { title: String::new(), grade: Grade::Review, replace }.apply(text));
        }
        let after = count(ws);
        old.iter().for_each(|(m, text)| ws.open(m, text.clone()));
        if after.values().map(Vec::len).sum::<usize>() > before {
            let why = after.values().flatten().next().map_or(String::new(), |d| d.message.clone());
            return no(format!("`{new}` cannot be the name: {why}"));
        }
        let files = &self.projects[i].project.files;
        let changes: serde_json::Map<String, Value> = old.iter().filter_map(|(m, text)| {
            let lines = Lines::new(text);
            let edits: Vec<Value> = by_module[m].iter().map(|(a, b)| json!({"range": range(&lines, *a as usize, *b as usize, self.bytes), "newText": new})).collect();
            Some((uri_of(files.get(m)?), json!(edits)))
        }).collect();
        Ok(json!({"changes": changes}))
    }

    fn symbols(&mut self, p: &Value) -> Answer {
        let (i, m) = self.document(p)?;
        let module = &self.projects[i].project.workspace.modules[&m];
        let lines = Lines::new(&module.text);
        let mut out: Vec<(usize, Value)> = Vec::new();
        for d in decls(&m, &module.checked.tree) {
            if d.node.kind == opoka_tree::Kind::Use {
                continue;
            }
            let name = d.path.strip_prefix(&format!("{m}.")).unwrap_or(&d.path);
            let kind = match d.node.kind {
                opoka_tree::Kind::Fn => 12,
                opoka_tree::Kind::Struct | opoka_tree::Kind::Union => 23,
                opoka_tree::Kind::Enum => 10,
                opoka_tree::Kind::Trait => 11,
                opoka_tree::Kind::Const | opoka_tree::Kind::Static => 14,
                opoka_tree::Kind::Impl => 3,
                _ => 5,
            };
            let mut v = json!({"name": name, "kind": kind, "range": span(&lines, d.node.span, self.bytes), "selectionRange": span(&lines, name_span(&module.text, d.node), self.bytes)});
            match d.place {
                DeclPlace::Member(at, _) => {
                    v["name"] = json!(name.rsplit('.').next().unwrap_or(name));
                    if let Some((_, o)) = out.iter_mut().find(|o| o.0 == at) {
                        match o["children"].as_array_mut() {
                            Some(c) => c.push(v),
                            None => o["children"] = json!([v]),
                        }
                    } else {
                        out.push((at, v));
                    }
                }
                DeclPlace::Item(at) => out.push((at, v)),
            }
        }
        Ok(out.into_iter().map(|x| x.1).collect())
    }

    fn find_symbols(&mut self, query: &str) -> Answer {
        let query = query.to_lowercase();
        let mut out = Vec::new();
        for i in 0..self.projects.len() {
            self.index(i);
            let project = &self.projects[i];
            let ix = project.index.as_ref().expect("just made");
            for s in ix.symbols.iter().filter(|s| s.name.to_lowercase().contains(&query)) {
                let Some(file) = project.project.files.get(&s.module) else { continue };
                let lines = Lines::new(&project.project.workspace.modules[&s.module].text);
                let kind = match s.kind { "function" => 12, "struct" | "union" => 23, "enum" => 10, "trait" => 11, "field" => 8, "variant" => 22, _ => 14 };
                out.push(json!({"name": s.name, "kind": kind, "containerName": s.path, "location": {"uri": uri_of(file), "range": span(&lines, s.at, self.bytes)}}));
            }
        }
        out.truncate(200);
        Ok(out.into())
    }

    fn actions(&mut self, p: &Value) -> Answer {
        let (i, m) = self.document(p)?;
        let path = self.projects[i].project.files[&m].clone();
        let text = self.text(i, &m).to_string();
        let lines = Lines::new(&text);
        let (from, to) = (offset(&lines, &p["range"]["start"], self.bytes), offset(&lines, &p["range"]["end"], self.bytes));
        let only: Option<Vec<&str>> = p["context"]["only"].as_array().map(|l| l.iter().filter_map(Value::as_str).collect());
        let wants = |kind: &str| only.as_ref().is_none_or(|o| o.iter().any(|k| kind == *k || kind.starts_with(&format!("{k}."))));
        let mut out = Vec::new();
        let ws = &mut self.projects[i].project.workspace;
        let mut problems = ws.problems(&[&m]).remove(&m).unwrap_or_default();
        let errors = !problems.is_empty();
        if !errors {
            problems = ws.lints(&[&m]).remove(&m).unwrap_or_default();
        }
        if wants("quickfix") {
            for d in problems.iter().filter(|d| d.start <= to && from <= d.end) {
                for x in &d.fixes {
                    let edits: Vec<Value> = x.replace.iter().map(|r| json!({"range": range(&lines, r.start, r.end, self.bytes), "newText": r.text})).collect();
                    let changes = BTreeMap::from([(uri_of(&path), edits)]);
                    out.push(json!({"title": x.title, "kind": "quickfix", "isPreferred": x.grade == Grade::Auto, "diagnostics": [shown(d, &lines, self.bytes)], "edit": {"changes": changes}}));
                }
            }
        }
        if wants("source.fixAll") && problems.iter().any(|d| d.fixes.iter().any(|f| f.grade == Grade::Auto)) {
            let _ = if errors { ws.repair(&m) } else { ws.tidy(&m) };
            let new = ws.modules[&m].text.clone();
            ws.open(&m, text.clone());
            if new != text {
                let changes = BTreeMap::from([(uri_of(&path), json!([{"range": range(&lines, 0, text.len(), self.bytes), "newText": new}]))]);
                out.push(json!({"title": "Apply every fix that is certain", "kind": "source.fixAll", "edit": {"changes": changes}}));
            }
        }
        Ok(out.into())
    }

    fn complete(&mut self, p: &Value) -> Answer {
        let (i, m, at) = self.place(p)?;
        let text = self.text(i, &m).to_string();
        let (place, whole) = complete::place(&text, at);
        if place == complete::Place::Nowhere {
            return Ok(json!([]));
        }
        // The text without the unfinished word takes the place of the module for a moment.
        let ws = &mut self.projects[i].project.workspace;
        ws.open(&m, whole);
        let found = opoka_query::with_program(&ws.inputs(), &ws.build.with_tests(true), |p| match &place {
            complete::Place::Member { start, end } => complete::members(p, &m, *start, *end),
            complete::Place::Import(path) => complete::imports(p, &m, path),
            _ => complete::names(p, &m, at),
        });
        ws.open(&m, text);
        Ok(found.into_iter().map(|c| {
            let mut v = json!({"label": c.name, "kind": c.kind});
            if !c.detail.is_empty() {
                v["detail"] = json!(c.detail);
            }
            if !c.about.is_empty() {
                v["documentation"] = json!({"kind": "markdown", "value": c.about});
            }
            v
        }).collect())
    }
}

/// A problem as editors get it.
fn shown(d: &Diagnostic, lines: &Lines, bytes: bool) -> Value {
    let message = match &d.hint {
        Some(h) => format!("{}\n{h}", d.message),
        None => d.message.clone(),
    };
    let mut v = json!({
        "range": range(lines, d.start, d.end, bytes),
        "severity": if d.severity == Severity::Error { 1 } else { 2 },
        "code": d.code,
        "source": "opc",
        "message": message,
    });
    // Editors show these pale.
    if matches!(d.code, "LNT-1" | "LNT-2" | "LNT-4" | "LNT-6") {
        v["tags"] = json!([1]);
    } else if d.code == "LNT-17" {
        v["tags"] = json!([2]);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_go_both_ways() {
        for (path, uri) in [("/a b/ż.op", "file:///a%20b/%C5%BC.op"), ("C:/x/y.op", "file:///C%3A/x/y.op")] {
            assert_eq!(uri_of(Path::new(path)), uri);
            assert_eq!(path_of(uri).unwrap(), Path::new(path));
        }
        assert_eq!(path_of("file:///c:/x.op").unwrap(), Path::new("c:/x.op"));
        assert_eq!(path_of("untitled:1"), None);
        assert!(same(Path::new("c:/Users/a/m.op"), Path::new("C:\\Users\\a\\m.op")) && !same(Path::new("/a/m.op"), Path::new("/a/M.op")));
    }

    #[test]
    fn columns_count_units() {
        let l = Lines::new("ab\nż𝄞x\n");
        assert_eq!(position(&l, 9, false), json!({"line": 1, "character": 3}));
        assert_eq!(position(&l, 9, true), json!({"line": 1, "character": 6}));
        for bytes in [false, true] {
            for at in [0, 2, 3, 5, 9, 10] {
                assert_eq!(offset(&l, &position(&l, at, bytes), bytes), at);
            }
        }
        assert_eq!(offset(&l, &json!({"line": 0, "character": 99}), false), 2);
        assert_eq!(offset(&l, &json!({"line": 99, "character": 0}), false), 11);
    }
}
