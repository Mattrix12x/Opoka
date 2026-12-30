//! Renderings of diagnostics as text: for people at a terminal and for models.

use crate::{Diagnostic, Fix, Lines};
use std::fmt::Write;

/// Text for a terminal, in the style of rustc.
pub fn human(d: &Diagnostic, file: &str, lines: &Lines) -> String {
    let (line, col) = lines.position(d.start);
    let source = lines.line(line);
    let gutter = " ".repeat(line.to_string().len());
    let width = source[..].chars().count() + 1 - (col - 1);
    let marks = lines.text[d.start..d.end].chars().take_while(|&c| c != '\n').count().clamp(1, width.max(1));
    // Tabs keep their width under the source line.
    let pad: String = source.chars().take(col - 1).map(|c| if c == '\t' { '\t' } else { ' ' }).collect();
    let mut out = format!("{}[{}]: {}\n", d.severity.name(), d.code, d.message);
    let _ = writeln!(out, "{gutter}--> {file}:{line}:{col}");
    let _ = writeln!(out, "{gutter} |\n{line} | {source}\n{gutter} | {pad}{}", "^".repeat(marks));
    if let Some(h) = &d.hint {
        let _ = writeln!(out, "{gutter} = hint: {h}");
    }
    for f in &d.fixes {
        let _ = writeln!(out, "{gutter} = fix ({}): {}", f.grade.name(), f.title);
    }
    if let Some(p) = address(d) {
        let _ = writeln!(out, "{gutter} = in: {p}");
    }
    out
}

/// Compact text for a model: the position, the rule, the address an edit can use, and the source
/// lines at fault, and for a fix the lines as they would become.
pub fn model(d: &Diagnostic, file: &str, lines: &Lines) -> String {
    let (line, col) = lines.position(d.start);
    let mut out = format!("{file}:{line}:{col}: {} {}: {}\n", d.severity.name(), d.code, d.message);
    if let Some(p) = address(d) {
        let _ = writeln!(out, "in: {p}");
    }
    let _ = writeln!(out, "{line}| {}", lines.line(line));
    if let Some(h) = &d.hint {
        let _ = writeln!(out, "hint: {h}");
    }
    for f in &d.fixes {
        let _ = writeln!(out, "fix ({}): {}", f.grade.name(), f.title);
        for (n, text) in changed_lines(f, lines) {
            let _ = writeln!(out, "{n}| {text}");
        }
    }
    out
}

fn address(d: &Diagnostic) -> Option<String> {
    let decl = d.decl.as_ref()?;
    Some(match &d.node {
        Some(n) if !n.is_empty() => format!("{decl} {n}"),
        _ => decl.clone(),
    })
}

/// The lines a fix changes, as they read after it, with their numbers in the fixed text.
fn changed_lines(f: &Fix, lines: &Lines) -> Vec<(usize, String)> {
    let fixed = f.apply(lines.text);
    let after = Lines::new(&fixed);
    let mut numbers = std::collections::BTreeSet::new();
    let mut shift = 0isize;
    for r in &f.replace {
        let start = (r.start as isize + shift) as usize;
        let (first, last) = (after.position(start).0, after.position(start + r.text.len()).0);
        numbers.extend(first..=last);
        shift += r.text.len() as isize - (r.end - r.start) as isize;
    }
    numbers.into_iter().map(|n| (n, after.line(n).to_string())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Grade, Replacement};

    fn example() -> (Diagnostic, &'static str) {
        let text = "fn f() {\n    let mut x = 1;\n}\n";
        let mut d = Diagnostic::error("SYN-16", 17, 20, "unexpected 'mut'; expected a pattern");
        d.hint = Some("mutable bindings are declared with `var`".into());
        d.decl = Some("m.error.0".into());
        d.fixes = vec![Fix {
            title: "declare it with `var`".into(),
            grade: Grade::Auto,
            replace: vec![Replacement { start: 13, end: 20, text: "var".into() }],
        }];
        (d, text)
    }

    #[test]
    fn human_text() {
        let (d, text) = example();
        assert_eq!(
            human(&d, "m.op", &Lines::new(text)),
            "error[SYN-16]: unexpected 'mut'; expected a pattern\n --> m.op:2:9\n  |\n2 |     let mut x = 1;\n  |         ^^^\n  \
             = hint: mutable bindings are declared with `var`\n  = fix (auto): declare it with `var`\n  = in: m.error.0\n"
        );
    }

    #[test]
    fn model_text() {
        let (d, text) = example();
        assert_eq!(
            model(&d, "m.op", &Lines::new(text)),
            "m.op:2:9: error SYN-16: unexpected 'mut'; expected a pattern\nin: m.error.0\n2|     let mut x = 1;\n\
             hint: mutable bindings are declared with `var`\nfix (auto): declare it with `var`\n2|     var x = 1;\n"
        );
    }

    #[test]
    fn a_problem_at_the_end_of_the_text_still_has_a_mark() {
        let text = "fn f(";
        let d = Diagnostic::error("SYN-1", 5, 5, "unexpected end of file");
        assert!(human(&d, "m.op", &Lines::new(text)).contains("1 | fn f(\n  |      ^\n"));
    }
}
