//! Debug information: for each instruction the file, the line and the column.

use opoka_lir::{Function, Loc, Module};
use rustc_hash::FxHashMap as HashMap;

pub struct Places {
    /// The metadata that comes after everything else, by its numbers.
    nodes: Vec<String>,
    files: Vec<usize>,
    unit: usize,
    /// The function that is being written, if it has a place.
    scope: Option<(usize, u32)>,
    /// Scopes for code of the function that comes from other files, and places.
    scopes: HashMap<u32, usize>,
    seen: HashMap<Loc, usize>,
    likely: Option<(usize, usize)>,
    ranges: HashMap<String, usize>,
}

fn quoted(s: &str) -> String {
    format!("\"{}\"", super::bytes(s.as_bytes()))
}

impl Places {
    pub fn new(m: &Module, name: &str) -> Places {
        let mut p = Places { nodes: Vec::new(), files: Vec::new(), unit: 0, scope: None, scopes: HashMap::default(), seen: HashMap::default(), likely: None, ranges: HashMap::default() };
        // Paths are as the compiler was given them, so a build does not depend on where it runs.
        let file = |p: &mut Places, path: &str| p.node(format!("!DIFile(filename: {}, directory: \".\")", quoted(path)));
        p.files = m.files.iter().map(|f| file(&mut p, f)).collect();
        if !p.files.is_empty() {
            let own = file(&mut p, name);
            p.unit = p.node(format!("distinct !DICompileUnit(language: DW_LANG_C99, file: !{own}, producer: \"opc {}\", isOptimized: true, runtimeVersion: 0, emissionKind: LineTablesOnly)", env!("CARGO_PKG_VERSION")));
        }
        p
    }
    fn node(&mut self, text: String) -> usize {
        self.nodes.push(text);
        self.nodes.len() - 1
    }

    /// Starts a function. The answer goes behind its attributes.
    pub fn enter(&mut self, f: &Function) -> String {
        self.scopes.clear();
        self.seen.clear();
        self.scope = None;
        let Some((file, line)) = f.place else { return String::new() };
        let shown = if f.shown.is_empty() { &f.name } else { &f.shown };
        let kind = self.node("!DISubroutineType(types: !{null})".into());
        let n = self.node(format!("distinct !DISubprogram(name: {}, linkageName: {}, scope: !{file}, file: !{file}, line: {line}, type: !{kind}, scopeLine: {line}, spFlags: DISPFlagDefinition | DISPFlagOptimized, unit: !{})", quoted(shown), quoted(&f.name), self.unit, file = self.files[file as usize]));
        self.scope = Some((n, file));
        format!(" !dbg !{n}")
    }
    /// What goes behind an instruction. A call needs a place, even if it has none.
    pub fn at(&mut self, at: Loc, call: bool) -> String {
        let Some((function, file)) = self.scope else { return String::new() };
        let at = if at.line == 0 { Loc::default() } else { at };
        if at.line == 0 && !call {
            return String::new();
        }
        if let Some(n) = self.seen.get(&at) {
            return format!(", !dbg !{n}");
        }
        let scope = if at.line == 0 || at.file == file {
            function
        } else if let Some(s) = self.scopes.get(&at.file) {
            *s
        } else {
            let s = self.node(format!("!DILexicalBlockFile(scope: !{function}, file: !{}, discriminator: 0)", self.files[at.file as usize]));
            self.scopes.insert(at.file, s);
            s
        };
        let n = self.node(format!("!DILocation(line: {}, column: {}, scope: !{scope})", at.line, at.column.min(65535)));
        self.seen.insert(at, n);
        format!(", !dbg !{n}")
    }

    /// Which way a branch goes most times.
    pub fn weights(&mut self, likely: Option<bool>) -> String {
        let Some(l) = likely else { return String::new() };
        let (yes, no) = match self.likely {
            Some(x) => x,
            None => {
                let x = (self.node("!{!\"branch_weights\", i32 2000, i32 1}".into()), self.node("!{!\"branch_weights\", i32 1, i32 2000}".into()));
                self.likely = Some(x);
                x
            }
        };
        format!(", !prof !{}", if l { yes } else { no })
    }
    /// Which numbers a load can give, or something else that is said by a list.
    pub fn list(&mut self, kind: &str, items: String) -> String {
        let n = match self.ranges.get(&items) {
            Some(n) => *n,
            None => {
                let n = self.node(format!("!{{{items}}}"));
                self.ranges.insert(items, n);
                n
            }
        };
        format!(", !{kind} !{n}")
    }

    pub fn finish(self) -> String {
        let mut out = String::new();
        let n = self.nodes.len();
        if !self.files.is_empty() {
            out.push_str(&format!("!llvm.dbg.cu = !{{!{}}}\n", self.unit));
        }
        out.push_str(&format!("!llvm.module.flags = !{{!{n}, !{}}}\n", n + 1));
        for (i, x) in self.nodes.iter().enumerate() {
            out.push_str(&format!("!{i} = {x}\n"));
        }
        out.push_str(&format!("!{n} = !{{i32 2, !\"Debug Info Version\", i32 3}}\n!{} = !{{i32 7, !\"Dwarf Version\", i32 4}}\n", n + 1));
        out
    }
}
