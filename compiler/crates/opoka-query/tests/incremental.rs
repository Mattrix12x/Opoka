//! What an earlier run has found is not found again, unless something that it depends on has changed.

use opoka_query::{check, Input, Store};

/// Checks modules with a store. Returns those that were looked at, and the codes of what is wrong.
fn run(store: &Store, texts: &[(&str, String)]) -> (Vec<String>, Vec<String>) {
    let trees: Vec<_> = texts.iter().map(|(name, text)| opoka_syntax::check::check(name, text)).collect();
    let inputs: Vec<_> = texts.iter().zip(&trees).map(|((path, text), t)| Input { path, text, tree: &t.tree }).collect();
    let mut found = check(&inputs, &opoka_query::Build::host(true), |_| true, Some(store));
    found.checked.sort();
    (found.checked, found.problems.values().flatten().map(|d| d.code.to_string()).collect())
}

#[test]
fn only_what_a_change_reaches_is_checked_again() {
    let root = std::env::temp_dir().join(format!("opc-incremental-{}", std::process::id()));
    let store = Store::open(&root);
    let base = "pub const SIZE: usize = 4;\n\npub fn half(n: u32) -> u32 {\n    return n / 2;\n}\n";
    let middle = "use base.half;\n\npub fn quarter(n: u32) -> u32 {\n    return half(half(n));\n}\n";
    let top = "use middle.quarter;\n\npub fn f(a: [u8; base.SIZE]) -> u32 {\n    return quarter(100);\n}\n";
    let texts = |base: &str, middle: &str| [("base", base.to_string()), ("middle", middle.to_string()), ("top", top.to_string())];
    let none: Vec<String> = Vec::new();
    let all = ["base", "middle", "top"].map(String::from).to_vec();

    assert_eq!(run(&store, &texts(base, middle)), (all.clone(), none.clone()));
    assert_eq!(run(&store, &texts(base, middle)), (none.clone(), none.clone()), "nothing has changed");
    // The body of a function matters only to its module.
    let other_body = base.replace("n / 2", "n >> 1");
    assert_eq!(run(&store, &texts(&other_body, middle)), (vec!["base".to_string()], none.clone()));
    // A mistake is found where it is made, every time.
    let broken = middle.replace("half(half(n))", "half(true)");
    for _ in 0..2 {
        assert_eq!(run(&store, &texts(base, &broken)), (vec!["middle".to_string()], vec!["TYP-45".to_string()]));
    }
    // A signature or the value of a constant matters to everyone.
    let other_type = base.replace("half(n: u32)", "half(n: u64)");
    let (checked, codes) = run(&store, &texts(&other_type, middle));
    assert_eq!(checked, all);
    assert!(!codes.is_empty());
    assert_eq!(run(&store, &texts(&base.replace("= 4", "= 5"), middle)), (all.clone(), none.clone()));
    // The links of a circle are found by different runs: `base` uses `top`, which uses `base` and
    // `middle`, which uses `base`.
    let circle = base.replace("return n / 2;", "return top.f([0; SIZE]);");
    let (checked, codes) = run(&store, &texts(&circle, middle));
    assert_eq!((checked, codes), (vec!["base".to_string()], vec!["MOD-6".to_string(); 4]));
    // If code calculates a constant, every body counts.
    let calculated = base.replace("= 4;", "= size();\n\nfn size() -> usize {\n    return 4;\n}");
    assert_eq!(run(&store, &texts(&calculated, middle)), (all.clone(), none.clone()));
    assert_eq!(run(&store, &texts(&calculated.replace("return 4", "return 6"), middle)), (all, none));
    Store::clear(&root);
}
