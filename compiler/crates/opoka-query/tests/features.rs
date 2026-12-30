//! Each feature of the language is in a test: the table of node kinds says what a program can be made of, and
//! each kind, with each word and each option that it can have, and each kind of node at each of its places,
//! must be in a program that runs and says itself whether the results are right. What cannot be there is named
//! below, with the test that has it instead.

use opoka_syntax::check::check;
use opoka_tree::{FieldType, Kind, Node, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// What no program can have, although the table of node kinds does not say so. Each is an error, with a test in
/// `codes.txt` or in the specification.
const NEVER: &[(&str, &str)] = &[
    ("error", "stands for text that is wrong"),
    ("error.raw is there", "stands for text that is wrong"),
    ("asm.lines is empty", "an `asm` block has code"),
    ("asm_operand.words is empty", "an operand says where it is"),
    ("attr.args is empty", "an attribute without arguments has no parentheses"),
    ("attr_word.args is empty", "an attribute without arguments has no parentheses"),
    ("closure.captures is empty", "a closure that captures nothing has no brackets (SYN-37)"),
    ("closure.params: param_more", "only a function of C takes any number of arguments (FFI-7)"),
    ("closure.params: param_self", "only a method has `self`"),
    ("extern_block.members: const", "C has functions and variables (FFI-3)"),
    ("extern_block.members: enum", "C has functions and variables (FFI-3)"),
    ("extern_block.members: extern_block", "C has functions and variables (FFI-3)"),
    ("extern_block.members: impl", "C has functions and variables (FFI-3)"),
    ("extern_block.members: struct", "C has functions and variables (FFI-3)"),
    ("extern_block.members: trait", "C has functions and variables (FFI-3)"),
    ("extern_block.members: type_alias", "C has functions and variables (FFI-3)"),
    ("extern_block.members: union", "C has functions and variables (FFI-3)"),
    ("extern_block.members: use", "C has functions and variables (FFI-3)"),
    ("extern_block.vis = internal", "the members have a visibility (SYN-5)"),
    ("extern_block.vis = pub", "the members have a visibility (SYN-5)"),
    ("file.items is empty", "a program has something to run"),
    ("impl.members: assoc_type", "an impl sets a type, with `=`"),
    ("impl.vis = internal", "the members have a visibility (SYN-5)"),
    ("impl.vis = pub", "the members have a visibility (SYN-5)"),
    ("index.args is empty", "an index is something"),
    ("len_path.path is empty", "a path has a name"),
    ("pat_ctor.path is empty", "a path has a name"),
    ("pat_path.path is empty", "a path has a name"),
    ("type_path.segments is empty", "a path has a name"),
    ("use.path is empty", "a path has a name"),
    ("pat_or.alts is empty", "a choice has parts"),
    ("payload_named.fields is empty", "a variant without a payload has no parentheses"),
    ("payload_positional.types is empty", "a variant without a payload has no parentheses"),
    ("segment.args is empty", "a type without arguments has no brackets"),
    ("trait.members: type_alias", "a trait declares a type, without `=`"),
    ("type_dyn.bounds is empty", "an object has a trait"),
    ("union.generics: generic_effect", "a union holds no functions that could have it"),
    ("union.generics: generic_item", "an `I.Item` may borrow, and there are no `ref` unions"),
];

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
        if e.is_dir() {
            files(&e, out);
        } else if e.extension().is_some_and(|x| x == "op") {
            out.push(e);
        }
    }
}

fn collect(n: &Node, out: &mut BTreeSet<String>) {
    let info = n.kind.info();
    out.insert(info.name.to_string());
    for (i, field) in info.fields.iter().enumerate() {
        let at = format!("{}.{}", info.name, field.name);
        match n.get(i) {
            Value::Absent => _ = out.insert(format!("{at} is left out")),
            Value::Flag(b) => _ = out.insert(format!("{at} = {b}")),
            Value::Node(c) => _ = out.insert(format!("{at}: {}", c.kind.name())),
            Value::List(l) => {
                if l.is_empty() {
                    out.insert(format!("{at} is empty"));
                }
                if l.len() > 1 {
                    out.insert(format!("{at} has several"));
                }
                l.iter().for_each(|c| _ = out.insert(format!("{at}: {}", c.kind.name())));
            }
            Value::Texts(l) => _ = out.insert(format!("{at} {}", if l.is_empty() { "is empty" } else { "has one" })),
            Value::Word(_) => _ = out.insert(format!("{at} = {}", n.word(i).unwrap())),
            Value::Text(_) => _ = out.insert(format!("{at} is there")),
        }
    }
    n.children().for_each(|c| collect(c, out));
}

#[test]
fn each_feature_runs_in_a_test() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut all = Vec::new();
    for dir in ["tests/run", "tests/hosted", "tests/native", "tests/freestanding", "tests/ffi", "tests/traps", "stdlib"] {
        files(&root.join(dir), &mut all);
    }
    let mut seen = BTreeSet::new();
    for f in &all {
        collect(&check("m", &std::fs::read_to_string(f).unwrap()).tree, &mut seen);
    }
    let mut wanted = BTreeSet::new();
    for n in 1.. {
        let Some(kind) = Kind::from_number(n) else { break };
        let info = kind.info();
        wanted.insert(info.name.to_string());
        for field in info.fields {
            let at = format!("{}.{}", info.name, field.name);
            if field.optional {
                wanted.insert(format!("{at} is left out"));
            }
            match field.ty {
                FieldType::Word(words) => words.iter().for_each(|w| _ = wanted.insert(format!("{at} = {w}"))),
                FieldType::Flag => wanted.extend([format!("{at} = false"), format!("{at} = true")]),
                FieldType::Node(kinds) => {
                    // Each expression can stand in each other one, and so can types and patterns. That is a
                    // matter of the grammar, and each once is enough.
                    let few = kinds.len() < 15 && !["type_", "pat_"].iter().any(|t| kinds[0].name().starts_with(t));
                    kinds.iter().filter(|k| few && k.name() != "error").for_each(|k| _ = wanted.insert(format!("{at}: {}", k.name())));
                    if field.list {
                        wanted.extend([format!("{at} is empty"), format!("{at} has several")]);
                    }
                }
                _ if field.list => wanted.extend([format!("{at} is empty"), format!("{at} has one")]),
                _ => _ = wanted.insert(format!("{at} is there")),
            }
        }
    }
    let never: BTreeSet<String> = NEVER.iter().map(|x| x.0.to_string()).collect();
    let missing: Vec<&String> = wanted.iter().filter(|w| !seen.contains(*w) && !never.contains(*w)).collect();
    assert!(missing.is_empty(), "no program that runs has these: {missing:#?}");
    let there: Vec<&String> = never.iter().filter(|w| seen.contains(*w) || !wanted.contains(*w)).collect();
    assert!(there.is_empty(), "these are there after all: {there:#?}");
    println!("{} features in {} programs", wanted.len(), all.len());
}
