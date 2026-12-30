//! Diagnostics (chapter 14 §3, TD-019). Every problem is one structured object. Its code is the ID
//! of the specification rule it breaks, so the specification itself explains it. Renderings turn
//! the object into JSON, text for a terminal, or compact text for a model.

use serde_json::{json, Value};

pub mod explain;
pub mod lint;
pub mod render;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
}

impl Severity {
    pub fn name(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
        }
    }
}

/// How far a fix can be trusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Grade {
    /// The meaning is certain: a tool can apply the fix without review.
    Auto,
    /// The result parses, but only the author knows whether it says what was meant.
    Review,
}

impl Grade {
    pub fn name(self) -> &'static str {
        match self {
            Grade::Auto => "auto",
            Grade::Review => "review",
        }
    }
}

/// Text to put in place of the bytes `start..end` of the module's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replacement {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// A change that removes the problem.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fix {
    pub title: String,
    pub grade: Grade,
    /// In order, without overlaps.
    pub replace: Vec<Replacement>,
}

impl Fix {
    /// Whether the replacements are in order and do not overlap.
    pub fn is_ordered(&self) -> bool {
        self.replace.iter().all(|r| r.start <= r.end) && self.replace.windows(2).all(|w| w[0].end <= w[1].start)
    }

    /// The text with the fix applied.
    pub fn apply(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len() + 16);
        let mut at = 0;
        for r in &self.replace {
            out.push_str(&text[at..r.start]);
            out.push_str(&r.text);
            at = r.end;
        }
        out.push_str(&text[at..]);
        out
    }
}

/// One problem in one module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// The rule of the specification that is broken, such as `SYN-20`.
    pub code: &'static str,
    pub severity: Severity,
    pub message: String,
    /// The bytes of the module's text that are at fault.
    pub start: usize,
    pub end: usize,
    /// For a syntax error: what was read, and everything that could have come instead.
    pub found: Option<String>,
    pub expected: Vec<String>,
    /// Advice for a likely cause.
    pub hint: Option<String>,
    /// The declaration the problem is in, and the node, when they have addresses (REP-8, REP-10).
    pub decl: Option<String>,
    pub node: Option<String>,
    pub fixes: Vec<Fix>,
}

impl Diagnostic {
    pub fn error(code: &'static str, start: usize, end: usize, message: impl Into<String>) -> Diagnostic {
        Diagnostic {
            code,
            severity: Severity::Error,
            message: message.into(),
            start,
            end,
            found: None,
            expected: Vec::new(),
            hint: None,
            decl: None,
            node: None,
            fixes: Vec::new(),
        }
    }

    /// Adds advice on what to write instead.
    pub fn hint(&mut self, hint: impl Into<String>) {
        self.hint = Some(hint.into());
    }

    /// The JSON object of chapter 14 §3. `module` is the module's path and `lines` its text.
    pub fn json(&self, module: &str, lines: &Lines) -> Value {
        let mut v = json!({
            "code": self.code,
            "category": category(self.code),
            "severity": self.severity.name(),
            "module": module,
            "message": self.message,
            "span": lines.span(self.start, self.end),
        });
        let o = v.as_object_mut().unwrap();
        if let Some(f) = &self.found {
            o.insert("found".into(), json!(f));
            o.insert("expected".into(), json!(self.expected));
        }
        for (key, value) in [("hint", &self.hint), ("decl", &self.decl), ("node", &self.node)] {
            if let Some(s) = value {
                o.insert(key.into(), json!(s));
            }
        }
        if !self.fixes.is_empty() {
            let fixes = self.fixes.iter().map(|f| {
                let replace: Vec<Value> = f.replace.iter().map(|r| json!({"start": r.start, "end": r.end, "text": r.text})).collect();
                json!({"title": f.title, "grade": f.grade.name(), "replace": replace})
            });
            o.insert("fixes".into(), fixes.collect());
        }
        v
    }
}

/// What kind of rule a code names, for tools that sort or count problems.
pub fn category(code: &str) -> &'static str {
    match code.split('-').next().unwrap_or("") {
        "LEX" => "lexical",
        "SYN" => "syntax",
        "CAN" => "form",
        "TYP" => "types",
        "MEM" => "ownership",
        "EFF" => "effects",
        "ERR" => "failures",
        "CON" => "concurrency",
        "MOD" => "modules",
        "CMP" | "ATT" => "compile_time",
        "UNS" | "FFI" | "HW" => "unsafe",
        "CTR" => "contracts",
        "HOL" => "holes",
        "REP" => "representation",
        "LNT" => "lint",
        _ => "limit",
    }
}

/// How late a rule is checked. What an earlier check finds can hide problems from the later ones.
pub fn stage(code: &str) -> usize {
    match category(code) {
        "lexical" | "syntax" | "form" => 0,
        "modules" => 1,
        "effects" => 3,
        "ownership" | "concurrency" => 4,
        "lint" => 5,
        _ => 2,
    }
}

/// Sorts diagnostics into the order every tool reports them in: by position, then by code.
pub fn sort(diagnostics: &mut [Diagnostic]) {
    diagnostics.sort_by(|a, b| (a.start, a.end, a.code, &a.message).cmp(&(b.start, b.end, b.code, &b.message)));
}

/// Lines and columns of a text. Both count from 1, and columns count characters (code points).
pub struct Lines<'t> {
    pub text: &'t str,
    starts: Vec<usize>,
}

impl<'t> Lines<'t> {
    pub fn new(text: &'t str) -> Lines<'t> {
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        Lines { text, starts }
    }

    pub fn position(&self, offset: usize) -> (usize, usize) {
        let line = self.starts.partition_point(|&s| s <= offset);
        (line, self.text[self.starts[line - 1]..offset].chars().count() + 1)
    }

    /// The text of a line, without its line break.
    pub fn line(&self, number: usize) -> &'t str {
        let start = self.starts[number - 1];
        let end = self.starts.get(number).map_or(self.text.len(), |&s| s - 1);
        &self.text[start..end]
    }

    pub fn count(&self) -> usize {
        self.starts.len()
    }

    /// The byte offset of a line and column, if the text has them.
    pub fn offset(&self, line: usize, col: usize) -> Option<usize> {
        let start = *self.starts.get(line.checked_sub(1)?)?;
        let text = self.line(line);
        let col = col.checked_sub(1)?;
        text.char_indices().map(|(i, _)| i).chain([text.len()]).nth(col).map(|i| start + i)
    }

    pub fn span(&self, start: usize, end: usize) -> Value {
        let (line, col) = self.position(start);
        json!({"start": start, "end": end, "line": line, "col": col})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_count_characters_from_one() {
        let l = Lines::new("ab\n\u{e9}\u{e9}x\n");
        assert_eq!(l.position(0), (1, 1));
        assert_eq!(l.position(2), (1, 3));
        assert_eq!(l.position(3), (2, 1));
        assert_eq!(l.position(7), (2, 3));
        assert_eq!(l.position(9), (3, 1));
        assert_eq!((l.line(2), l.line(3), l.count()), ("\u{e9}\u{e9}x", "", 3));
        for offset in [0, 1, 2, 3, 5, 7, 8, 9] {
            let (line, col) = l.position(offset);
            assert_eq!(l.offset(line, col), Some(offset));
        }
        assert_eq!((l.offset(1, 4), l.offset(4, 1), l.offset(0, 1), l.offset(1, 0)), (None, None, None, None));
    }

    #[test]
    fn fixes_apply_all_their_replacements() {
        let r = |start, end, text: &str| Replacement { start, end, text: text.into() };
        let f = Fix { title: String::new(), grade: Grade::Auto, replace: vec![r(0, 1, "Z"), r(2, 2, "+"), r(3, 4, "")] };
        assert_eq!(f.apply("abcd"), "Zb+c");
    }
}
