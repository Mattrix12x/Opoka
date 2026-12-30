//! Edits by address (REP-16..18): each way to write a place reproduces it, batches are atomic, and
//! addresses refer to the module before the batch.

mod common;

use opoka_syntax::edit::{self, apply, parse_envelope, Edit, Op, Refusal};
use opoka_syntax::{check::check, decl, module, print};
use opoka_tree::{path, Kind, Node};
use common::{parsing_sources, Rng};

/// Applies edits and returns the module's canonical text, which must parse.
fn edited(m: &str, text: &str, edits: &[Edit]) -> Result<String, Vec<(usize, Refusal)>> {
    let applied = apply(m, &module(text).unwrap(), edits)?;
    let printed = print::print(&applied.file);
    let again = module(&printed).unwrap_or_else(|e| panic!("the edited module does not parse: {e}\n{printed}"));
    Ok(print::print(&again))
}

fn edit(op: Op, target: &str, node: &str, text: &str) -> Edit {
    Edit { op, target: target.into(), node: node.into(), text: text.into() }
}

#[test]
fn writing_a_declaration_back_changes_nothing() {
    let mut count = 0;
    for (name, text) in parsing_sources() {
        let t = module(&text).unwrap();
        let canonical = print::print(&t);
        for d in decl::decls("m", &t) {
            // Two chapter examples declare a name twice on purpose.
            if decl::find("m", &t, &d.path).is_err() {
                continue;
            }
            let e = edit(Op::ReplaceDecl, &d.path, "", &print::print_fragment(d.node));
            assert!(edited("m", &canonical, &[e]).unwrap() == canonical, "{name}: {}", d.path);
            count += 1;
        }
    }
    assert!(count > 250, "only {count} declarations");
}

#[test]
fn writing_a_node_back_changes_nothing() {
    let (mut written, mut refused) = (0, std::collections::BTreeSet::new());
    for (name, text) in parsing_sources() {
        let t = module(&text).unwrap();
        let canonical = print::print(&t);
        let t = module(&canonical).unwrap();
        for d in decl::decls("m", &t) {
            if decl::find("m", &t, &d.path).is_err() {
                continue;
            }
            let mut nodes: Vec<(String, &Node)> = Vec::new();
            path::walk(d.node, &mut |p, n| nodes.push((p.to_string(), n)));
            for (p, n) in nodes.into_iter().skip(1) {
                let e = edit(Op::ReplaceNode, &d.path, &p, &print::print_fragment(n));
                match apply("m", &t, &[e]) {
                    Ok(a) => {
                        written += 1;
                        assert_eq!(a.file.difference(&t), None, "{name}: {} {p}", d.path);
                    }
                    Err(r) => {
                        let message = r[0].1.to_string();
                        assert!(message.contains("cannot be written on its own"), "{name}: {} {p}: {message}", d.path);
                        refused.insert(n.kind.name());
                    }
                }
            }
        }
    }
    assert!(written > 3500, "only {written} nodes");
    // Everything else can be written on its own.
    let parts = ["asm_operand", "bound", "fstr_interp", "fstr_text", "pat_lit", "pat_path", "pat_wild", "payload_field", "segment"];
    assert!(refused.iter().all(|k| parts.contains(k)), "{refused:?}");
}

const GEOMETRY: &str = "\
use alloc.vec.Vec;

/// A square.
pub struct Square {
    side: u32,
}

impl Square {
    pub fn new(side: u32) -> Square {
        return Square(side: side);
    }

    pub fn area(&self) -> u32 {
        // The side is small.
        let s = self.side;
        return s * s;
    }
}

fn total(squares: &Vec[Square]) -> u32 {
    return todo(\"add up\");
}
";

#[test]
fn each_operation_does_what_it_says() {
    let one = |e: Edit| edited("geometry", GEOMETRY, &[e]).unwrap_or_else(|r| panic!("{r:?}"));
    let text = one(edit(Op::ReplaceDecl, "geometry.total", "", "fn total(squares: &Vec[Square]) -> u64 { return 0; }"));
    assert!(text.ends_with("}\n\nfn total(squares: &Vec[Square]) -> u64 {\n    return 0;\n}\n"));

    let text = one(edit(Op::InsertBefore, "geometry.total", "", "const N: u32 = 1;\nconst M: u32 = 2;"));
    assert!(text.contains("}\n\nconst N: u32 = 1;\n\nconst M: u32 = 2;\n\nfn total("));

    let text = one(edit(Op::InsertEnd, "geometry.Square.impl", "", "pub fn side(&self) -> u32 { return self.side; }"));
    assert!(text.contains("        return s * s;\n    }\n\n    pub fn side(&self) -> u32 {\n        return self.side;\n    }\n}\n"), "{text}");

    let text = one(edit(Op::InsertEnd, "geometry", "", "fn last() { }\n// the end"));
    assert!(text.ends_with("fn last() {\n}\n\n// the end\n"), "{text}");

    let text = one(edit(Op::DeleteDecl, "geometry.Square.new", "", ""));
    assert!(text.contains("impl Square {\n    pub fn area(&self)"), "{text}");

    let text = one(edit(Op::FillHole, "geometry.total", "body/stmts[0]/value", "squares.len()"));
    assert!(text.contains("    return squares.len();"));

    // A statement can become several, or none, and a list can grow at its end.
    let text = one(edit(Op::ReplaceNode, "geometry.Square.area", "body/stmts[0]", "let s = self.side;\nassert(s < 65536);"));
    assert!(text.contains("        let s = self.side;\n        assert(s < 65536);\n        return s * s;"), "{text}");
    let text = one(edit(Op::ReplaceNode, "geometry.Square.area", "body/stmts[2]", "f();"));
    assert!(text.contains("        return s * s;\n        f();\n    }"), "{text}");
    let text = one(edit(Op::ReplaceNode, "geometry.total", "body/stmts[0]", ""));
    assert!(text.ends_with("-> u32 {\n}\n"), "{text}");

    // An absent clause can be written, and a clause that is there can be removed.
    let text = one(edit(Op::ReplaceNode, "geometry.total", "effects", "effects [alloc]"));
    assert!(text.contains("fn total(squares: &Vec[Square]) effects [alloc] -> u32 {"), "{text}");
    let text = one(edit(Op::ReplaceNode, "geometry.total", "ret", ""));
    assert!(text.contains("fn total(squares: &Vec[Square]) {"), "{text}");

    // Parentheses follow the tree, not the text of the edit.
    let text = one(edit(Op::ReplaceNode, "geometry.Square.area", "body/stmts[1]/value/lhs", "s + 1"));
    assert!(text.contains("return (s + 1) * s;"), "{text}");
}

#[test]
fn a_batch_is_addressed_by_the_module_before_it() {
    let edits = [
        edit(Op::ReplaceNode, "geometry.Square.area", "body/stmts[0]", ""),
        edit(Op::ReplaceNode, "geometry.Square.area", "body/stmts[1]/value", "self.side * self.side"),
        edit(Op::InsertBefore, "geometry.Square", "", "const FIRST: u32 = 1;"),
        edit(Op::InsertBefore, "geometry.Square", "", "const SECOND: u32 = 2;"),
        edit(Op::DeleteDecl, "geometry.total", "", ""),
        edit(Op::InsertAfter, "geometry.total", "", "fn sum() { }"),
    ];
    let text = edited("geometry", GEOMETRY, &edits).unwrap();
    assert!(text.contains("        return self.side * self.side;\n"), "{text}");
    assert!(!text.contains("let s") && !text.contains("fn total"));
    assert!(text.contains("const FIRST: u32 = 1;\n\nconst SECOND: u32 = 2;\n\n/// A square.\n"), "{text}");
    assert!(text.ends_with("}\n\nfn sum() {\n}\n"), "{text}");
}

#[test]
fn a_batch_is_refused_as_a_whole() {
    let refused = |edits: &[Edit]| {
        let t = module(GEOMETRY).unwrap();
        apply("geometry", &t, edits).expect_err("the batch is refused").into_iter().map(|(i, r)| format!("{i}: {r}")).collect::<Vec<_>>()
    };
    let good = edit(Op::DeleteDecl, "geometry.total", "", "");
    let r = refused(&[good.clone(), edit(Op::ReplaceDecl, "geometry.nothing", "", "fn a() { }"), edit(Op::ReplaceDecl, "geometry.Square.new", "", "fn new( { }")]);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0], "1: no declaration is named `geometry.nothing`");
    assert!(r[1].starts_with("2: in the new text, 1:9: syntax error"), "{}", r[1]);

    let r = refused(&[edit(Op::ReplaceDecl, "area", "", "fn area() { }")]);
    assert!(r[0].ends_with("did you mean `geometry.Square.area`?"), "{}", r[0]);
    // An edit inside a declaration that another edit replaces, and two edits of one node.
    let inside = edit(Op::FillHole, "geometry.total", "body/stmts[0]/value", "0");
    assert_eq!(refused(&[good, inside.clone()]), ["1: this edit changes the same place as edit 1"]);
    assert_eq!(refused(&[inside.clone(), inside]).len(), 1);

    for (e, message) in [
        (edit(Op::ReplaceDecl, "geometry.total", "", "fn a() { } fn b() { }"), "exactly one declaration"),
        (edit(Op::InsertAfter, "geometry.total", "", "  // only a comment"), "no declaration"),
        (edit(Op::InsertEnd, "geometry.total", "", "fn a() { }"), "has no members"),
        (edit(Op::FillHole, "geometry.total", "body", "0"), "not a hole"),
        (edit(Op::ReplaceNode, "geometry.Square.area", "body/stmts[0]/init", ""), "exactly one node"),
        (edit(Op::ReplaceNode, "geometry.total", "body/stmts[7]", "f();"), "the list has 1 elements"),
        (edit(Op::ReplaceNode, "geometry.total", "params[0]/type/inner/segments[0]", "Vec"), "cannot be written on its own"),
        (edit(Op::ReplaceNode, "geometry.total", "name", "sum"), "holds no node"),
    ] {
        let r = refused(std::slice::from_ref(&e));
        assert!(r[0].contains(message), "{e:?}\n{}", r[0]);
    }
}

#[test]
fn comments_that_disappear_are_reported() {
    let t = module(GEOMETRY).unwrap();
    let lost = |e: Edit| apply("geometry", &t, &[e]).unwrap().lost_comments;
    assert_eq!(
        lost(edit(Op::ReplaceDecl, "geometry.Square", "", "pub struct Square {\n    side: u64,\n}")),
        [(0, vec!["/// A square.".to_string()])]
    );
    assert_eq!(lost(edit(Op::ReplaceDecl, "geometry.Square", "", "/// A square.\nstruct Square { }")), []);
    assert_eq!(lost(edit(Op::DeleteDecl, "geometry.Square", "", "")), []);
}

#[test]
fn a_broken_item_can_be_repaired_by_its_address() {
    let text = "fn good() {\n}\n\nfn broken() {\n    let mut x = 1;\n}\n\nfn other( {\n}\n";
    let c = check("m", text);
    let found: Vec<_> = c.diagnostics.iter().map(|d| (d.code, d.decl.clone().unwrap())).collect();
    assert_eq!(found, [("SYN-16", "m.error.0".to_string()), ("SYN-1", "m.error.1".to_string())]);
    let e = edit(Op::ReplaceDecl, "m.error.0", "", "fn broken() {\n    var x = 1;\n}");
    let fixed = print::print(&apply("m", &c.tree, &[e]).unwrap().file);
    let c = check("m", &fixed);
    assert_eq!(c.diagnostics.len(), 1, "{fixed}");
    assert_eq!(c.diagnostics[0].decl.as_deref(), Some("m.error.0"));
    let kinds: Vec<Kind> = decl::decls("m", &c.tree).iter().map(|d| d.node.kind).collect();
    assert_eq!(kinds, [Kind::Fn, Kind::Fn, Kind::Error]);
}

#[test]
fn envelopes() {
    let text = "```\n@@ replace-decl geometry.area\npub fn area() {\n    a[0] = 1;\n}\n@@ end\n\n@@ delete-decl geometry.old\n@@ insert-decl end geometry\nfn a() { }\n@@ end\n\
                @@ replace-node geometry.f body/stmts[0]\n@@ end\n```\n";
    let edits = parse_envelope(text).unwrap();
    assert_eq!(edits.len(), 4);
    assert_eq!(edits[0].text, "pub fn area() {\n    a[0] = 1;\n}\n");
    assert_eq!((edits[1].op, edits[1].target.as_str()), (Op::DeleteDecl, "geometry.old"));
    assert_eq!((edits[3].node.as_str(), edits[3].text.as_str()), ("body/stmts[0]", ""));
    // Writing the edits out again gives the same edits.
    let again: String = edits.iter().map(|e| format!("{}\n{}@@ end\n", edit::header(e), e.text)).collect();
    assert_eq!(parse_envelope(&again).unwrap(), edits);

    for (text, line, message) in [
        ("fn f() { }\n", 1, "outside an edit"),
        ("@@ replace-decl m.f\nfn f() { }\n", 1, "no `@@ end` line"),
        ("@@ replace-decl m.f\nfn f() { }\n@@ replace-decl m.g\n@@ end", 1, "no `@@ end` line"),
        ("\n@@ replace m.f\n@@ end\n", 2, "`replace` is not an edit"),
        ("@@ replace-node m.f\n1\n@@ end\n", 1, "`@@ replace-node DECL NODE`"),
        ("@@ end\n", 1, "without an edit"),
        ("\n\n", 1, "no edit in this text"),
        ("@@ delete-decl m.f\nfn g() { }\n", 1, "no `@@ end` line"),
        ("@@ replace-decl m.f\nfn f() { }\n@@ end\nfn g() { }\n", 4, "outside an edit"),
    ] {
        let (n, m) = parse_envelope(text).unwrap_err();
        assert!(n == line && m.contains(message), "{text}\n{n}: {m}");
    }
}

/// Batches of random edits taken from the program itself never crash, and what is applied parses.
#[test]
fn random_batches_give_programs_that_parse() {
    let mut r = Rng(0x1234_5678_9abc_def1);
    let sources: Vec<Node> = parsing_sources().iter().map(|(_, t)| module(t).unwrap()).filter(|t| check("m", &print::print(t)).is_ok()).collect();
    let (mut applied, mut refused) = (0, 0);
    for _ in 0..3000 {
        let t = &sources[r.below(sources.len())];
        let decls = decl::decls("m", t);
        if decls.is_empty() {
            continue;
        }
        let batch: Vec<Edit> = (0..1 + r.below(4))
            .map(|_| {
                let d = &decls[r.below(decls.len())];
                let other = &decls[r.below(decls.len())];
                let mut paths: Vec<(String, &Node)> = Vec::new();
                path::walk(d.node, &mut |p, n| paths.push((p.to_string(), n)));
                let (p, _) = &paths[r.below(paths.len())];
                let (_, n) = &paths[r.below(paths.len())];
                match r.below(6) {
                    0 => edit(Op::ReplaceDecl, &d.path, "", &print::print_fragment(other.node)),
                    1 => edit(Op::InsertBefore, &d.path, "", &print::print_fragment(other.node)),
                    2 => edit(Op::InsertAfter, &d.path, "", &print::print_fragment(other.node)),
                    3 => edit(Op::DeleteDecl, &d.path, "", ""),
                    _ => edit(Op::ReplaceNode, &d.path, p, &print::print_fragment(n)),
                }
            })
            .collect();
        match apply("m", t, &batch) {
            Ok(a) => {
                applied += 1;
                let printed = print::print(&a.file);
                if let Err(e) = module(&printed) {
                    // The only way out: a closure inside an f-string interpolation (LEX-17).
                    assert!(printed.contains("f\"") && e.contains("interpolation"), "{e}\n{batch:?}\n{printed}");
                }
            }
            Err(_) => refused += 1,
        }
    }
    assert!(applied > 500 && refused > 100, "{applied} applied, {refused} refused");
}
