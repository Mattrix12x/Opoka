//! Each program of `lints.txt` gets the remarks that it states and no others, and fixes that are certain leave a
//! program without errors, which says nothing more about what they have removed.

use opoka_diag::lint::{Level, LINTS};
use opoka_diag::Diagnostic;
use opoka_lint::{check, Levels};
use opoka_query::{Build, Input};
use opoka_syntax::check::check_for;
use std::collections::BTreeSet;

/// The remarks on a program without errors, or its errors.
fn remarks(text: &str, levels: &Levels) -> Result<Vec<Diagnostic>, Vec<Diagnostic>> {
    let build = Build::host(true);
    let checked = check_for("example", text, &build);
    let input = [Input { path: "example", text, tree: &checked.tree }];
    let mut errors = checked.diagnostics.clone();
    errors.extend(opoka_query::check(&input, &build, |_| true, None).problems.remove("example").unwrap_or_default());
    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(opoka_query::with_program(&input, &build, |p| check(p, levels, |s| s.path == "example").remove("example").unwrap_or_default()))
}

fn line(text: &str, at: usize) -> usize {
    1 + text[..at].matches('\n').count()
}
fn shown(text: &str, all: &[Diagnostic]) -> Vec<String> {
    all.iter().map(|d| format!("{} {}: {}", line(text, d.start), d.code, d.message)).collect()
}

fn cases() -> Vec<(String, String)> {
    let file = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/lints.txt")).unwrap();
    file.split("\n== ").skip(1).map(|c| c.split_once('\n').unwrap()).map(|(n, t)| (n.to_string(), t.to_string())).collect()
}

#[test]
fn programs_get_their_remarks() {
    let mut wrong = Vec::new();
    let mut seen = BTreeSet::new();
    for (name, text) in cases() {
        // The marks are comments, which count in some places.
        let plain: String = text.lines().map(|l| l.split(" //~").next().unwrap().to_string() + "\n").collect();
        let want: Vec<(usize, &str)> = text.lines().enumerate().filter_map(|(i, l)| Some((i + 1, l.split("//~ ").nth(1)?))).collect();
        seen.extend(want.iter().map(|w| w.1.to_string()));
        match remarks(&plain, &Levels::default()) {
            Err(e) => wrong.push(format!("{name} has errors: {:#?}", shown(&plain, &e))),
            Ok(found) => {
                let got: Vec<(usize, &str)> = found.iter().map(|d| (line(&plain, d.start), d.code)).collect();
                if got != want {
                    wrong.push(format!("{name} wants {want:?}: {:#?}", shown(&plain, &found)));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let untested: Vec<&str> = LINTS.iter().filter(|l| l.level != Level::Off && !seen.contains(l.code)).map(|l| l.code).collect();
    assert!(untested.is_empty(), "no program shows {untested:?}");
}

#[test]
fn certain_fixes_are_right() {
    let mut fixed = BTreeSet::new();
    for (name, text) in cases() {
        let mut text: String = text.lines().map(|l| l.split(" //~").next().unwrap().to_string() + "\n").collect();
        for round in 0.. {
            assert!(round < 10, "{name} never ends");
            let found = remarks(&text, &Levels::default()).unwrap_or_else(|e| panic!("{name}: {:#?}\n{text}", shown(&text, &e)));
            let (next, applied) = opoka_syntax::repair::round(&text, &found);
            if applied.is_empty() {
                break;
            }
            fixed.extend(applied.iter().map(|a| found[a.problem].code));
            text = next;
        }
    }
    assert_eq!(fixed.into_iter().collect::<Vec<_>>(), ["LNT-1", "LNT-2", "LNT-3", "LNT-8"]);
}

#[test]
fn levels_decide() {
    let text = "pub fn same(a: f64, b: f64) -> bool {\n    var c: f64 = a;\n    return c == b;\n}\n";
    let mut levels = Levels::default();
    levels.set("needless_var", Level::Off).unwrap();
    levels.set("float_equality", Level::Error).unwrap();
    levels.set("LNT-19", Level::Warning).unwrap();
    let found = remarks(text, &levels).unwrap();
    assert_eq!(found.iter().map(|d| (d.code, d.severity.name())).collect::<Vec<_>>(), [("LNT-19", "warning"), ("LNT-18", "error")]);
    assert!(levels.set("no_such_lint", Level::Off).is_err());
}

#[test]
fn every_lint_is_explained() {
    for l in LINTS {
        let e = opoka_diag::explain::explain(l.code).unwrap_or_else(|| panic!("docs/LINTS.md does not explain {}", l.code));
        assert!(e.rule.contains(&format!("`{}`", l.name)), "{} has another name in docs/LINTS.md", l.code);
        assert_eq!(e.rule.contains("(off)"), l.level == Level::Off, "{}", l.code);
    }
}
