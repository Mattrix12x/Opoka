//! Small programs about ownership, with the verdict that each must get.

use std::collections::BTreeSet;

/// The codes that a program is refused with.
fn codes(text: &str) -> (BTreeSet<&'static str>, String) {
    let checked = opoka_syntax::check::check("case", text);
    let mut all = checked.diagnostics.clone();
    let input = opoka_query::Input { path: "case", text, tree: &checked.tree };
    let found = opoka_query::check(&[input], &opoka_query::Build::host(true), |_| true, None).problems.remove("case").unwrap_or_default();
    opoka_syntax::check::merge("case", &checked.tree, found, &mut all);
    let lines = opoka_diag::Lines::new(text);
    let shown = all.iter().map(|d| opoka_diag::render::human(d, "case", &lines)).collect::<Vec<_>>().join("\n");
    (all.iter().map(|d| d.code).collect(), shown)
}

#[test]
fn each_program_gets_its_verdict() {
    let all = include_str!("ownership.txt").split("\n#### ").skip(1);
    let (mut count, mut wrong) = (0, Vec::new());
    for case in all {
        let (title, text) = case.split_once('\n').expect("a title and a program");
        let (verdict, name) = title.split_once(' ').expect("a verdict and a name");
        let (found, shown) = codes(text);
        let expected: BTreeSet<&str> = if verdict == "accept" { BTreeSet::new() } else { BTreeSet::from([verdict]) };
        if found != expected {
            wrong.push(format!("== {name}: expected {verdict}\n{shown}"));
        }
        count += 1;
    }
    assert!(wrong.is_empty(), "{} of {count} are wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert!(count > 80, "only {count} cases were read");
}
