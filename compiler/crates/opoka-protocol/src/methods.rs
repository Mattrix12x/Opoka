//! The methods of the protocol (chapter 14 §5). One table lists them with their parameters; it
//! checks requests, and `describe` turns it into documentation, so the two cannot disagree.

use std::collections::BTreeMap;
use crate::workspace::{header, Change, EditError, Module, Workspace};
use crate::{Error, INVALID_PARAMS, METHOD_NOT_FOUND, NOT_FOUND, REFUSED, VERSION};
use opoka_diag::{explain, render, Diagnostic, Lines};
use opoka_syntax::check::{check, fragment};
use opoka_syntax::decl::decls;
use opoka_syntax::edit::{self, parse_envelope, Edit, Op, Refusal};
use opoka_syntax::parser::{check_prefix, grammar, Prefix};
use opoka_syntax::print::{print, print_flat, print_fragment};
use opoka_syntax::tree::FragmentError;
use opoka_tree::path::{walk, NodePath};
use opoka_tree::{field as f, hash, json, Kind, Node, CAT_STMT, LANGUAGE_VERSION};
use serde_json::{json, Map, Value};

pub(crate) type Params = Map<String, Value>;
pub(crate) type Reply = Result<String, Error>;

#[derive(Clone, Copy)]
pub enum Type {
    Text,
    Number,
    Flag,
    Edits,
    OneOf(&'static [&'static str]),
}

pub struct Param {
    pub name: &'static str,
    pub ty: Type,
    pub required: bool,
    pub about: &'static str,
}

pub struct Method {
    pub name: &'static str,
    pub about: &'static str,
    pub params: &'static [Param],
    run: fn(&mut Workspace, &Params) -> Reply,
}

const fn need(name: &'static str, ty: Type, about: &'static str) -> Param {
    Param { name, ty, required: true, about }
}
const fn may(name: &'static str, ty: Type, about: &'static str) -> Param {
    Param { name, ty, required: false, about }
}

const MODULE: &str = "The path of a module, such as `geometry` or `std.io`.";
const DECL: &str = "A DeclPath, such as `geometry.Square.area`.";
const NODE: &str = "A NodePath in the declaration, such as `body/stmts[0]`.";
const AS_TEXT: Type = Type::OneOf(&["objects", "text"]);
const PHRASES: Type = Type::OneOf(&["file", "item", "impl_member", "trait_member", "stmt", "block", "expr", "type", "pattern"]);

pub const METHODS: &[Method] = &[
    Method { name: "describe", about: "Describe this server: versions, what it checks, and every method with its parameters.", params: &[], run: describe },
    Method {
        name: "open",
        about: "Add a module to the workspace, or replace its text, and check it.",
        params: &[need("module", Type::Text, MODULE), need("text", Type::Text, "The text of the module.")],
        run: open,
    },
    Method { name: "close", about: "Remove a module from the workspace.", params: &[need("module", Type::Text, MODULE)], run: close },
    Method {
        name: "check",
        about: "Report every problem in one module or in all of them.",
        params: &[
            may("module", Type::Text, "Only this module."),
            may("as", AS_TEXT, "`objects` (default) for tools, `text` for a compact form that a model can read."),
            may("explain", Type::Flag, "Add to each diagnostic the text of its rule, and its `context`: the lines around it, the declaration that it is in, and what that uses."),
        ],
        run: check_modules,
    },
    Method {
        name: "fix",
        about: "Apply every fix that is certain, or one fix that a diagnostic offers, and check the module again.",
        params: &[
            need("module", Type::Text, MODULE),
            may("diagnostic", Type::Number, "The position, from 0, of a diagnostic in the module's list; without it, every fix graded `auto` is applied."),
            may("fix", Type::Number, "Which of its fixes, from 0; the first if absent."),
            may("dry_run", Type::Flag, "Return the new text, and change nothing."),
        ],
        run: fix,
    },
    Method {
        name: "lint",
        about: "Report what is allowed and most likely not meant in one module, or in all of them. If the program has errors, it reports those.",
        params: &[
            may("module", Type::Text, "Only this module."),
            may("as", AS_TEXT, "`objects` (default) for tools, `text` for a compact form that a model can read."),
            may("explain", Type::Flag, "Add to each diagnostic the text of its rule, and its `context`: the lines around it, the declaration that it is in, and what that uses."),
        ],
        run: lint,
    },
    Method {
        name: "check_prefix",
        about: "Say whether a text can be the start of a program, and list every token that may come next.",
        params: &[
            need("text", Type::Text, "The unfinished text."),
            may("phrase", PHRASES, "What the text is the start of; `file` (default) is a whole module."),
        ],
        run: prefix,
    },
    Method { name: "format", about: "Return a module's text in canonical form.", params: &[need("text", Type::Text, "The text of a module.")], run: format_text },
    Method {
        name: "outline",
        about: "List the declarations of a module with their addresses.",
        params: &[
            need("module", Type::Text, MODULE),
            may("hashes", Type::Flag, "Add the interface hash and the body hash of each declaration (REP-15)."),
        ],
        run: outline,
    },
    Method {
        name: "signature",
        about: "Return what users of a declaration, or of a whole module, can rely on: its text without bodies.",
        params: &[need("of", Type::Text, "A DeclPath or a module path.")],
        run: signature,
    },
    Method {
        name: "show",
        about: "Return the text or the tree of a declaration or of a node in it.",
        params: &[
            need("decl", Type::Text, DECL),
            may("node", Type::Text, NODE),
            may("as", Type::OneOf(&["text", "tree"]), "`text` (default) is canonical text, `tree` is OP-JSON."),
        ],
        run: show,
    },
    Method {
        name: "nodes",
        about: "List the statements and other parts of a declaration with the NodePaths that edits use.",
        params: &[need("decl", Type::Text, DECL), may("as", AS_TEXT, "`objects` (default), or `text`: one line for each node.")],
        run: nodes,
    },
    Method {
        name: "node_at",
        about: "Find the declaration and the node at a position.",
        params: &[
            need("module", Type::Text, MODULE),
            need("line", Type::Number, "The line, from 1."),
            need("col", Type::Number, "The column in characters, from 1."),
        ],
        run: node_at,
    },
    Method { name: "holes", about: "List the holes, `todo(..)`, that are left to fill.", params: &[may("module", Type::Text, "Only this module.")], run: holes },
    Method {
        name: "dependencies",
        about: "List what a declaration uses, as far as names tell. Members of values need types, so only their names are given.",
        params: &[need("decl", Type::Text, DECL)],
        run: dependencies,
    },
    Method {
        name: "dependents",
        about: "List the declarations that use this one, and those that may, through a member of the same name.",
        params: &[need("decl", Type::Text, DECL)],
        run: dependents,
    },
    Method {
        name: "apply_edits",
        about: "Apply a batch of edits, all or none. Addresses refer to the modules as they are before the batch.",
        params: &[
            may("envelope", Type::Text, "The edits as a model writes them: `@@ replace-decl DECL`, the new text, `@@ end`."),
            may("edits", Type::Edits, "The edits as objects, instead of an envelope."),
            may("dry_run", Type::Flag, "Report what the batch would do, and change nothing."),
        ],
        run: apply_edits,
    },
    Method {
        name: "run",
        about: "Run `main` in the interpreter, and return what it writes and how it ends. It has no files and no network.",
        params: &[
            may("module", Type::Text, "The module whose `main` is meant, if there are several."),
            may("input", Type::Text, "What the program reads from standard input."),
            may("steps", Type::Number, "How many steps it may take; 20 million if absent."),
            may("order", Type::Number, "In which order its threads run; 0 if absent. The same number gives the same order."),
        ],
        run: crate::run::run_main,
    },
    Method {
        name: "test",
        about: "Run the tests of one module or of all in the interpreter, each on its own.",
        params: &[
            may("module", Type::Text, "Only this module."),
            may("decl", Type::Text, "Only this test, by its DeclPath."),
            may("steps", Type::Number, "How many steps each may take; 20 million if absent."),
            may("order", Type::Number, "Run its threads only in this order, such as one that went wrong before."),
            may("orders", Type::Number, "In how many orders to try a test that starts threads; 64 if absent."),
        ],
        run: crate::run::run_tests,
    },
    Method {
        name: "type_of",
        about: "Return the type of an expression or of a variable, and the type it is used as if that is another.",
        params: &[need("decl", Type::Text, DECL), need("node", Type::Text, NODE)],
        run: crate::run::type_of,
    },
    Method {
        name: "guide",
        about: "Return a guide to the language: a few pages that are enough to write correct programs without having seen it before.",
        params: &[may("topic", Type::Text, "`language` (default), `threads` for threads, locks, channels and tasks, `c` for libraries in C and other languages, `targets` for other machines, `library` for a list of the modules of the library, or the path of a module, such as `core.math`, for what it has.")],
        run: |_, p| match guide(if text(p, "topic").is_empty() { "language" } else { text(p, "topic") }) {
            Some(t) => reply(json!({"text": t})),
            None => Err(Error::new(INVALID_PARAMS, format!("guide: {}", no_guide(text(p, "topic"))))),
        },
    },
    Method {
        name: "grammar",
        about: "Return the grammar of the language.",
        params: &[may("form", Type::OneOf(&["ebnf", "lark"]), "`ebnf` (default), or `lark` for tools that constrain decoding.")],
        run: grammar_text,
    },
    Method {
        name: "explain",
        about: "Explain a diagnostic code: the rule of the specification, and programs that break it.",
        params: &[need("code", Type::Text, "A code, such as `SYN-20`.")],
        run: explain_code,
    },
];

/// What someone needs who writes the language for the first time, or does several things at once, or works with code in
/// C, or for other machines.
pub const GUIDES: [(&str, &str); 5] = [
    ("language", include_str!("../../../../docs/GUIDE.md")),
    ("threads", include_str!("../../../../docs/THREADS.md")),
    ("c", include_str!("../../../../docs/FFI.md")),
    ("targets", include_str!("../../../../docs/TARGETS.md")),
    ("tools", include_str!("../../../../docs/TOOLS.md")),
];

/// The guide about a topic, or what a module of the library has.
pub fn guide(topic: &str) -> Option<String> {
    if topic == "library" {
        return Some(opoka_library::list_of_modules());
    }
    let found = GUIDES.iter().find(|g| g.0 == topic).map(|g| g.1.to_string());
    found.or_else(|| opoka_library::outline(topic))
}

pub fn no_guide(topic: &str) -> String {
    format!("there is no guide about `{topic}`; there are `language`, `threads`, `c`, `targets`, `tools`, `library`, and one about each module of the library, such as `core.math`")
}

/// The checks this version makes, and those that a complete compiler makes as well (PRO-12).
pub const CHECKED: &[&str] = &["syntax", "form", "names", "types", "effects", "ownership", "constants"];
/// What this compiler cannot check it refuses with the code `LIMIT`, so nothing is left out.
pub const UNCHECKED: &[&str] = &[];

/// Runs a method and returns its result as JSON text.
pub fn call(ws: &mut Workspace, method: &str, params: &Params) -> Reply {
    let Some(m) = METHODS.iter().find(|m| m.name == method) else {
        let names: Vec<&str> = METHODS.iter().map(|m| m.name).collect();
        return Err(Error::new(METHOD_NOT_FOUND, format!("there is no method `{method}`; the methods are {}", names.join(", "))));
    };
    let invalid = |message: String| Err(Error::new(INVALID_PARAMS, format!("{method}: {message}")));
    for p in m.params.iter().filter(|p| p.required) {
        if !params.contains_key(p.name) {
            return invalid(format!("the parameter `{}` is missing", p.name));
        }
    }
    for (name, value) in params {
        let Some(p) = m.params.iter().find(|p| p.name == name) else {
            let names: Vec<&str> = m.params.iter().map(|p| p.name).collect();
            let has = if names.is_empty() { "it takes none".to_string() } else { format!("it takes {}", names.join(", ")) };
            return invalid(format!("there is no parameter `{name}`; {has}"));
        };
        let (ok, wanted) = match p.ty {
            Type::Text => (value.is_string(), "a string".to_string()),
            Type::Number => (value.is_u64(), "a whole number".to_string()),
            Type::Flag => (value.is_boolean(), "true or false".to_string()),
            Type::Edits => (value.is_array(), "a list of edits".to_string()),
            Type::OneOf(words) => (value.as_str().is_some_and(|v| words.contains(&v)), format!("one of {}", words.join(", "))),
        };
        if !ok {
            return invalid(format!("`{name}` must be {wanted}"));
        }
    }
    (m.run)(ws, params)
}

pub(crate) fn text<'p>(p: &'p Params, name: &str) -> &'p str {
    p.get(name).and_then(Value::as_str).unwrap_or("")
}

pub(crate) fn reply(v: Value) -> Reply {
    Ok(v.to_string())
}

pub(crate) fn not_found(message: String) -> Error {
    Error::new(NOT_FOUND, message)
}

pub(crate) fn module<'w>(ws: &'w Workspace, name: &str) -> Result<&'w Module, Error> {
    ws.modules.get(name).ok_or_else(|| not_found(ws.no_module(name)))
}

fn describe(_: &mut Workspace, _: &Params) -> Reply {
    let methods: Vec<Value> = METHODS
        .iter()
        .map(|m| {
            let properties: Map<String, Value> = m.params.iter().map(|p| (p.name.to_string(), schema(p))).collect();
            let required: Vec<&str> = m.params.iter().filter(|p| p.required).map(|p| p.name).collect();
            json!({
                "name": m.name,
                "about": m.about,
                "params": {"type": "object", "properties": properties, "required": required, "additionalProperties": false},
            })
        })
        .collect();
    reply(json!({"protocol": VERSION, "language": LANGUAGE_VERSION, "checked": CHECKED, "unchecked": UNCHECKED, "methods": methods}))
}

fn schema(p: &Param) -> Value {
    let mut s = match p.ty {
        Type::Text => json!({"type": "string"}),
        Type::Number => json!({"type": "integer", "minimum": 0}),
        Type::Flag => json!({"type": "boolean"}),
        Type::OneOf(words) => json!({"enum": words}),
        Type::Edits => json!({"type": "array", "items": {
            "type": "object",
            "properties": {
                "op": {"enum": ["replace-decl", "insert-decl", "delete-decl", "replace-node", "fill-hole"]},
                "at": {"enum": ["before", "after", "end"], "description": "For insert-decl."},
                "target": {"type": "string", "description": "A DeclPath, or with `end` a module or a block of members."},
                "node": {"type": "string", "description": "A NodePath, for replace-node and fill-hole."},
                "text": {"type": "string", "description": "The new text; delete-decl takes none."},
            },
            "required": ["op", "target"],
            "additionalProperties": false,
        }}),
    };
    s["description"] = json!(p.about);
    s
}

fn open(ws: &mut Workspace, p: &Params) -> Reply {
    let name = text(p, "module");
    let segment = |s: &str| s.starts_with(|c: char| c.is_ascii_lowercase()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if !name.split('.').all(segment) {
        return Err(Error::new(INVALID_PARAMS, format!("`{name}` is not a module path; its segments are lower_snake_case, separated by `.` (MOD-4)")));
    }
    ws.open(name, text(p, "text").to_string());
    reply(checked(ws, &[name], Form::default()))
}

fn close(ws: &mut Workspace, p: &Params) -> Reply {
    let name = text(p, "module");
    module(ws, name)?;
    ws.modules.remove(name);
    reply(json!({"module": name}))
}

fn check_modules(ws: &mut Workspace, p: &Params) -> Reply {
    let names = chosen(ws, p)?;
    reply(checked(ws, &names, Form::of(p)))
}

/// How diagnostics are given.
#[derive(Clone, Copy, Default)]
pub(crate) struct Form {
    as_text: bool,
    explain: bool,
}
impl Form {
    fn of(p: &Params) -> Form {
        Form { as_text: text(p, "as") == "text", explain: p.get("explain").and_then(Value::as_bool) == Some(true) }
    }
}
/// One module, or all that are worked on.
fn chosen<'w>(ws: &'w Workspace, p: &'w Params) -> Result<Vec<&'w str>, Error> {
    match p.get("module").and_then(Value::as_str) {
        Some(name) => module(ws, name).map(|_| vec![name]),
        None => Ok(ws.own()),
    }
}

/// The remarks on a program without errors (PRO-23).
fn lint(ws: &mut Workspace, p: &Params) -> Reply {
    let names = chosen(ws, p)?;
    let all: Vec<&str> = ws.modules.keys().map(String::as_str).collect();
    let errors = ws.problems(&all);
    let wrong: Vec<&str> = all.into_iter().filter(|m| !errors[*m].is_empty()).collect();
    if !wrong.is_empty() {
        let mut r = json!({"modules": wrong, "errors": errors.values().map(Vec::len).sum::<usize>(), "warnings": 0});
        list(ws, &mut r, &wrong, &errors, Form::of(p));
        return reply(r);
    }
    let found = ws.lints(&names);
    let mut r = json!({"modules": names, "errors": 0});
    r["errors"] = json!(found.values().flatten().filter(|d| d.severity == opoka_diag::Severity::Error).count());
    r["warnings"] = json!(found.values().flatten().filter(|d| d.severity == opoka_diag::Severity::Warning).count());
    list(ws, &mut r, &names, &found, Form::of(p));
    reply(r)
}
/// Adds diagnostics to a result in the form that is asked for.
fn list(ws: &Workspace, r: &mut Value, names: &[&str], problems: &BTreeMap<String, Vec<Diagnostic>>, form: Form) {
    let found = names.iter().flat_map(|&n| problems.get(n).into_iter().flatten().map(move |d| (n, &ws.modules[n], d)));
    if form.as_text {
        let parts: Vec<String> = found.map(|(n, m, d)| render::model(d, n, &Lines::new(&m.text))).collect();
        r["text"] = json!(parts.join("\n"));
    } else {
        r["diagnostics"] = found.map(|(n, m, d)| {
            let mut v = d.json(n, &Lines::new(&m.text));
            if let Some(file) = ws.files.get(n) {
                v["file"] = json!(file);
            }
            if form.explain {
                if let Some(e) = explain::explain(d.code) {
                    v["explanation"] = json!(e.rule);
                }
                v["context"] = context(ws, n, d);
            }
            v
        }).collect();
    }
}

/// What somebody has to know to repair something without reading the whole program (PRO-24).
fn context(ws: &Workspace, name: &str, d: &Diagnostic) -> Value {
    let m = &ws.modules[name];
    let lines = Lines::new(&m.text);
    let (first, last) = (lines.position(d.start).0, lines.position(d.end.max(d.start)).0);
    let shown = first.saturating_sub(2).max(1)..=(last + 2).min(lines.count()).min(first + 12);
    let mut out = json!({"lines": shown.map(|i| json!({"line": i, "text": lines.line(i)})).collect::<Vec<_>>()});
    let all = decls(name, &m.checked.tree);
    let around = all.iter().filter(|x| x.node.span.start as usize <= d.start && d.end <= x.node.span.end as usize).min_by_key(|x| x.node.span.end - x.node.span.start);
    let form = |n: &Node| print_fragment(&hash::interface_form(n));
    if let Some(x) = around {
        out["declaration"] = json!(form(x.node));
        // The smallest part of it that the problem is in decides what else matters.
        let used = ws.dependencies(name, x.node, x.place);
        out["uses"] = used.declarations.iter().filter(|u| **u != x.path).filter_map(|u| Some((u.clone(), json!(form(ws.decl(u).ok()?.1.node))))).collect::<Map<_, _>>().into();
        if !used.external.is_empty() {
            out["imports"] = json!(used.external);
        }
    }
    out
}

/// The result of a check. It says what was checked, so that "no problems" is never read as more
/// than it means (PRO-12).
pub(crate) fn checked(ws: &Workspace, names: &[&str], form: Form) -> Value {
    let mut r = json!({"modules": names, "checked": CHECKED, "unchecked": UNCHECKED});
    let problems = ws.problems(names);
    r["errors"] = json!(problems.values().map(Vec::len).sum::<usize>());
    list(ws, &mut r, names, &problems, form);
    r
}

fn fix(ws: &mut Workspace, p: &Params) -> Reply {
    let name = text(p, "module");
    let m = module(ws, name)?;
    let number = |k: &str| p.get(k).and_then(Value::as_u64).map(|n| n as usize);
    let before = m.text.clone();
    let (fixed, applied) = match number("diagnostic") {
        None if p.contains_key("fix") => return Err(Error::new(INVALID_PARAMS, "fix: `fix` chooses among the fixes of a `diagnostic`, which is missing")),
        None => {
            let applied = ws.repair(name);
            (ws.modules[name].text.clone(), applied)
        }
        Some(i) => {
            let problems = ws.problems(&[name]);
            let d = problems[name].get(i).ok_or_else(|| not_found(format!("`{name}` has no diagnostic {i}")))?;
            let k = number("fix").unwrap_or(0);
            let f = d.fixes.get(k).ok_or_else(|| not_found(format!("diagnostic {i} of `{name}` has no fix {k}")))?;
            let line = Lines::new(&m.text).position(f.replace.first().map_or(d.start, |r| r.start)).0;
            (f.apply(&m.text), vec![(line, f.title.clone())])
        }
    };
    let dry_run = p.get("dry_run").and_then(Value::as_bool).unwrap_or(false);
    ws.open(name, fixed.clone());
    let left = ws.problems(&[name]).remove(name).unwrap_or_default();
    if dry_run {
        ws.open(name, before);
    }
    let lines = Lines::new(&fixed);
    let applied: Vec<Value> = applied.into_iter().map(|(line, title)| json!({"line": line, "title": title})).collect();
    let left: Vec<Value> = left.iter().map(|d| d.json(name, &lines)).collect();
    reply(json!({"module": name, "text": fixed, "applied": applied, "diagnostics": left}))
}

fn prefix(_: &mut Workspace, p: &Params) -> Reply {
    let phrase = Some(text(p, "phrase")).filter(|s| !s.is_empty()).unwrap_or("file");
    reply(match check_prefix(phrase, text(p, "text")) {
        Prefix::Valid { next, complete } => {
            let g = grammar();
            json!({"valid": true, "complete": complete, "next": g.expected_labels(&next), "tokens": g.names(&next)})
        }
        Prefix::LexError(e) => json!({"valid": false, "message": e.to_string()}),
        Prefix::SyntaxError(e) => json!({"valid": false, "message": e.to_string()}),
    })
}

fn format_text(_: &mut Workspace, p: &Params) -> Reply {
    let t = text(p, "text");
    if let Ok(tree) = opoka_syntax::module(t) {
        return reply(json!({"text": print(&tree)}));
    }
    let c = check("module", t);
    let lines = Lines::new(t);
    let mut e = Error::new(REFUSED, "the text has errors, so it has no canonical form");
    e.data = Some(json!({"diagnostics": c.diagnostics.iter().map(|d| d.json("module", &lines)).collect::<Vec<_>>()}));
    Err(e)
}

fn outline(ws: &mut Workspace, p: &Params) -> Reply {
    let name = text(p, "module");
    let m = module(ws, name)?;
    let lines = Lines::new(&m.text);
    let list: Vec<Value> = decls(name, &m.checked.tree)
        .into_iter()
        .map(|d| {
            let own = header(d.node);
            let mut v = json!({"decl": d.path, "kind": d.node.kind.name(), "line": lines.position(d.node.span.start as usize).0});
            if let Some(vis) = d.node.kind.info().fields.iter().position(|x| x.name == "vis").and_then(|k| d.node.word(k)) {
                v["vis"] = json!(vis);
            }
            let hashes = p.get("hashes").and_then(Value::as_bool).unwrap_or(false);
            if let (true, Ok(i), Ok(b)) = (hashes, hash::interface_hash(&own), hash::body_hash(&own)) {
                v["interface_hash"] = json!(i.to_string());
                v["body_hash"] = json!(b.to_string());
            }
            v
        })
        .collect();
    reply(json!({"module": name, "declarations": list}))
}

fn signature(ws: &mut Workspace, p: &Params) -> Reply {
    let of = text(p, "of");
    let t = match ws.modules.get(of) {
        Some(m) => {
            let mut file = m.checked.tree.clone();
            if let opoka_tree::Value::List(items) = &mut file.fields[f::FILE_ITEMS] {
                items.iter_mut().for_each(|i| *i = hash::interface_form(i));
            }
            print(&file)
        }
        None => print_fragment(&hash::interface_form(ws.decl(of).map_err(not_found)?.1.node)),
    };
    reply(json!({"of": of, "text": t}))
}

/// The node that `decl` and `node` name.
pub(crate) fn target<'w>(ws: &'w Workspace, p: &Params) -> Result<&'w Node, Error> {
    let (module, d) = ws.decl(text(p, "decl")).map_err(not_found)?;
    let path = NodePath::parse(text(p, "node")).map_err(|e| Error::new(INVALID_PARAMS, e))?;
    // Found again from the module, whose tree outlives the declaration's record.
    let file = &ws.modules[module].checked.tree;
    let decl = d.place.steps(file).into_iter().fold(file, |n, at| opoka_tree::path::child(n, at).expect("the declaration exists"));
    path.get(decl).map_err(not_found)
}

fn show(ws: &mut Workspace, p: &Params) -> Reply {
    let n = target(ws, p)?;
    let mut r = json!({"decl": text(p, "decl"), "node": text(p, "node"), "kind": n.kind.name()});
    if text(p, "as") != "tree" {
        r["text"] = json!(print_fragment(n));
        return reply(r);
    }
    // The tree is written by its own encoder, which is the only canonical one (REP-12).
    let tree = json::encode_node(n).map_err(|e| Error::new(REFUSED, e))?;
    let head = r.to_string();
    Ok(format!(r#"{},"tree":{tree}}}"#, head.strip_suffix('}').expect("an object")))
}

/// The kinds that `nodes` lists: what one edit usually replaces.
fn listed(kind: Kind) -> bool {
    CAT_STMT.contains(&kind) || matches!(kind, Kind::Arm | Kind::Param | Kind::ParamSelf | Kind::Contract | Kind::Field | Kind::Variant | Kind::Fn)
}

fn nodes(ws: &mut Workspace, p: &Params) -> Reply {
    let (module, d) = ws.decl(text(p, "decl")).map_err(not_found)?;
    let lines = Lines::new(&ws.modules[module].text);
    let mut rows: Vec<(String, &'static str, usize, String)> = Vec::new();
    walk(d.node, &mut |path, n| {
        if !path.0.is_empty() && listed(n.kind) {
            let mut bare = n.clone();
            bare.trivia = Default::default();
            let flat = print_flat(&bare);
            let first = flat.lines().next().unwrap_or("");
            let short: String = first.chars().take(80).collect();
            let more = if short.len() < flat.len() { " ..." } else { "" };
            rows.push((path.to_string(), n.kind.name(), lines.position(n.span.start as usize).0, format!("{short}{more}")));
        }
    });
    if text(p, "as") == "text" {
        let width = rows.iter().map(|r| r.0.len()).max().unwrap_or(0);
        let list: String = rows.iter().map(|r| format!("{:width$}  {}\n", r.0, r.3)).collect();
        return reply(json!({"decl": d.path, "text": list}));
    }
    let list: Vec<Value> = rows.into_iter().map(|(node, kind, line, text)| json!({"node": node, "kind": kind, "line": line, "text": text})).collect();
    reply(json!({"decl": d.path, "nodes": list}))
}

fn node_at(ws: &mut Workspace, p: &Params) -> Reply {
    let name = text(p, "module");
    let m = module(ws, name)?;
    let number = |k: &str| p.get(k).and_then(Value::as_u64).unwrap_or(0) as usize;
    let (line, col) = (number("line"), number("col"));
    let Some(at) = Lines::new(&m.text).offset(line, col) else {
        return Err(not_found(format!("`{name}` has no line {line} with a column {col}")));
    };
    let holds = |n: &Node| (n.span.start as usize..n.span.end as usize).contains(&at);
    let Some(d) = decls(name, &m.checked.tree).into_iter().filter(|d| holds(d.node)).min_by_key(|d| d.node.span.end - d.node.span.start) else {
        return Err(not_found(format!("no declaration is at {line}:{col}")));
    };
    let mut found = (String::new(), d.node);
    walk(d.node, &mut |path, n| {
        // Parents come first, so the last match is the innermost.
        if holds(n) {
            found = (path.to_string(), n);
        }
    });
    reply(json!({"decl": d.path, "node": found.0, "kind": found.1.kind.name(), "text": print_fragment(found.1)}))
}

fn holes(ws: &mut Workspace, p: &Params) -> Reply {
    let only = p.get("module").and_then(Value::as_str);
    if let Some(name) = only {
        module(ws, name)?;
    }
    let names: Vec<&str> = ws.modules.keys().map(String::as_str).filter(|n| only.is_none_or(|o| o == *n)).collect();
    // What the position of each hole expects, by module and place (HOL-2).
    let known: BTreeMap<(String, u32), Value> = opoka_query::with_program(&ws.inputs(), &ws.build.with_tests(true), |program| {
        program.check(|s| names.contains(&s.path));
        let holes = program.cx.holes.borrow();
        let about = holes.iter().map(|h| {
            let variables: Vec<Value> = h.names.iter().map(|(n, t)| json!({"name": n, "type": program.cx.show(*t)})).collect();
            let expected = h.expected.map(|t| program.cx.show(t));
            let place = (program.cx.modules[h.module].path.to_string(), h.span.start);
            (place, json!({"expected": expected, "effects": h.effects.names(), "names": variables}))
        });
        about.collect()
    });
    let mut list = Vec::new();
    for name in names {
        let m = &ws.modules[name];
        let lines = Lines::new(&m.text);
        for d in decls(name, &m.checked.tree) {
            // Members are visited on their own.
            let own = header(d.node);
            walk(&own, &mut |path, n| {
                if n.kind == Kind::Todo {
                    let note = n.text(f::TODO_NOTE).map(|s| s.trim_matches('"').to_string());
                    let mut hole = json!({"decl": d.path, "node": path.to_string(), "note": note, "line": lines.position(n.span.start as usize).0});
                    if let Some(Value::Object(about)) = known.get(&(name.to_string(), n.span.start)).cloned() {
                        hole.as_object_mut().expect("just made").extend(about);
                    }
                    list.push(hole);
                }
            });
        }
    }
    reply(json!({"holes": list}))
}

fn dependencies(ws: &mut Workspace, p: &Params) -> Reply {
    let (module, d) = ws.decl(text(p, "decl")).map_err(not_found)?;
    let on = ws.dependencies(module, d.node, d.place);
    reply(json!({
        "decl": d.path,
        "declarations": on.declarations,
        "external": on.external,
        "unresolved": on.unresolved,
        "members": on.members,
    }))
}

fn dependents(ws: &mut Workspace, p: &Params) -> Reply {
    let decl = text(p, "decl");
    ws.decl(decl).map_err(not_found)?;
    let (sure, possible) = ws.dependents(decl);
    reply(json!({"decl": decl, "dependents": sure, "possible": possible}))
}

fn apply_edits(ws: &mut Workspace, p: &Params) -> Reply {
    let edits = match (p.get("envelope").and_then(Value::as_str), p.get("edits").and_then(Value::as_array)) {
        (Some(e), None) => parse_envelope(e).map_err(|(line, m)| {
            let mut e = Error::new(REFUSED, format!("line {line} of the envelope: {m}"));
            e.data = Some(json!({"line": line}));
            e
        })?,
        (None, Some(list)) => list.iter().enumerate().map(|(i, v)| object_edit(i, v)).collect::<Result<Vec<_>, _>>()?,
        _ => return Err(Error::new(INVALID_PARAMS, "apply_edits: give either `envelope` or `edits`")),
    };
    let dry_run = p.get("dry_run").and_then(Value::as_bool).unwrap_or(false);
    let done = ws.edit(&edits, !dry_run).map_err(|e| refusal(&edits, e))?;
    let changed: Vec<Value> = done
        .changed
        .iter()
        .map(|(decl, c)| {
            let what = match c {
                Change::Added => "added",
                Change::Removed => "removed",
                Change::Interface => "interface",
                Change::Body => "body",
            };
            json!({"decl": decl, "change": what})
        })
        .collect();
    let modules: Vec<Value> = done.modules.iter().map(|(m, (t, _))| json!({"module": m, "text": t})).collect();
    let mut left = Vec::new();
    for (m, (t, problems)) in &done.modules {
        let lines = Lines::new(t);
        left.extend(problems.iter().map(|d| d.json(m, &lines)));
    }
    let lost: Vec<Value> = done.lost_comments.iter().map(|(i, c)| json!({"edit": i, "comments": c})).collect();
    reply(json!({"applied": !dry_run, "modules": modules, "changed": changed, "recheck": done.recheck, "lost_comments": lost, "diagnostics": left}))
}

fn object_edit(i: usize, v: &Value) -> Result<Edit, Error> {
    let invalid = |m: String| Error::new(INVALID_PARAMS, format!("apply_edits: edits[{i}]: {m}"));
    let o = v.as_object().ok_or_else(|| invalid("an edit is an object".into()))?;
    if let Some(k) = o.keys().find(|k| !["op", "at", "target", "node", "text"].contains(&k.as_str())) {
        return Err(invalid(format!("there is no member `{k}`")));
    }
    let get = |k: &str| match o.get(k) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(invalid(format!("`{k}` must be a string"))),
    };
    let (op, at, node) = (get("op")?, get("at")?, get("node")?);
    let op = match (op.as_deref(), at.as_deref()) {
        (Some("replace-decl"), None) => Op::ReplaceDecl,
        (Some("delete-decl"), None) => Op::DeleteDecl,
        (Some("replace-node"), None) => Op::ReplaceNode,
        (Some("fill-hole"), None) => Op::FillHole,
        (Some("insert-decl"), Some("before")) => Op::InsertBefore,
        (Some("insert-decl"), Some("after")) => Op::InsertAfter,
        (Some("insert-decl"), Some("end")) => Op::InsertEnd,
        (Some("insert-decl"), _) => return Err(invalid("`at` must be before, after or end".into())),
        (Some(_), Some(_)) => return Err(invalid("only insert-decl takes `at`".into())),
        _ => return Err(invalid("`op` must be replace-decl, insert-decl, delete-decl, replace-node or fill-hole".into())),
    };
    if matches!(op, Op::ReplaceNode | Op::FillHole) != node.is_some() {
        return Err(invalid("replace-node and fill-hole take a `node`, and no other edit does".into()));
    }
    let target = get("target")?.ok_or_else(|| invalid("`target` is missing".into()))?;
    Ok(Edit { op, target, node: node.unwrap_or_default(), text: get("text")?.unwrap_or_default() })
}

fn refusal(edits: &[Edit], e: EditError) -> Error {
    let refused = match e {
        EditError::Refused(r) => r,
        EditError::Broken { module, after } => {
            let lines = Lines::new(&after.text);
            let mut e = Error::new(REFUSED, format!("nothing was changed: after these edits, `{module}` would not parse or would have two declarations with one address"));
            let list: Vec<Value> = after.checked.diagnostics.iter().map(|d| d.json(&module, &lines)).collect();
            e.data = Some(json!({"diagnostics": list, "text": after.text}));
            return e;
        }
    };
    let list: Vec<Value> = refused
        .iter()
        .map(|(i, r)| {
            let mut v = json!({"edit": i, "header": edit::header(&edits[*i]), "message": r.to_string()});
            if let Refusal::Text(e) = r {
                let d = fragment(e);
                v["message"] = json!(first_line(e));
                v["diagnostic"] = d.json("edit", &Lines::new(&edits[*i].text));
            }
            v
        })
        .collect();
    let mut e = Error::new(REFUSED, format!("nothing was changed: {} of {} edits cannot be applied", refused.len(), edits.len()));
    e.data = Some(json!({"refused": list}));
    e
}

fn first_line(e: &FragmentError) -> String {
    let all = e.to_string();
    format!("in the new text, {}", all.lines().next().unwrap_or(""))
}

fn grammar_text(_: &mut Workspace, p: &Params) -> Reply {
    let form = if text(p, "form") == "lark" { "lark" } else { "ebnf" };
    let t = match form {
        "lark" => include_str!("../../../../specification/grammar/opoka.lark"),
        _ => include_str!("../../../../specification/grammar/opoka.ebnf"),
    };
    reply(json!({"form": form, "text": t}))
}

fn explain_code(_: &mut Workspace, p: &Params) -> Reply {
    let code = text(p, "code");
    match explain::explain(code) {
        Some(e) => reply(json!({"code": code, "chapter": e.chapter, "rule": e.rule, "examples": e.examples})),
        None => Err(not_found(format!("the specification has no rule `{code}`; codes look like `SYN-20`"))),
    }
}
