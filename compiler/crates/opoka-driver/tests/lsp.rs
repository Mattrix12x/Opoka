//! The language server from the outside, as an editor sees it.

mod common;

use common::Place;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

struct Editor {
    server: Child,
    to: ChildStdin,
    from: BufReader<ChildStdout>,
    id: u64,
    /// The problems that the server has told last, by file.
    problems: std::collections::BTreeMap<String, Value>,
}

impl Editor {
    fn new(p: &Place) -> Editor {
        let mut server = Command::new(env!("CARGO_BIN_EXE_opc")).arg("lsp").env("OPC_CACHE", p.0.join("cache")).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let (to, from) = (server.stdin.take().unwrap(), BufReader::new(server.stdout.take().unwrap()));
        let mut e = Editor { server, to, from, id: 0, problems: Default::default() };
        let r = e.ask("initialize", json!({"capabilities": {}}));
        assert_eq!(r["capabilities"]["positionEncoding"], "utf-16");
        e.tell("initialized", json!({}));
        e
    }
    fn send(&mut self, v: Value) {
        let text = v.to_string();
        write!(self.to, "Content-Length: {}\r\n\r\n{text}", text.len()).unwrap();
        self.to.flush().unwrap();
    }
    fn tell(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }
    fn next(&mut self) -> Value {
        let mut length = 0;
        loop {
            let mut line = String::new();
            assert!(self.from.read_line(&mut line).unwrap() > 0, "the server has gone");
            if line.trim().is_empty() {
                break;
            }
            length = line.trim().strip_prefix("Content-Length: ").unwrap().parse().unwrap();
        }
        let mut bytes = vec![0; length];
        self.from.read_exact(&mut bytes).unwrap();
        let v: Value = serde_json::from_slice(&bytes).unwrap();
        if v["method"] == "textDocument/publishDiagnostics" {
            self.problems.insert(v["params"]["uri"].as_str().unwrap().rsplit('/').next().unwrap().into(), v["params"]["diagnostics"].clone());
        }
        v
    }
    fn answer(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        self.send(json!({"jsonrpc": "2.0", "id": self.id, "method": method, "params": params}));
        loop {
            let v = self.next();
            if v["id"] == self.id {
                return v;
            }
        }
    }
    fn ask(&mut self, method: &str, params: Value) -> Value {
        let v = self.answer(method, params);
        assert!(v.get("error").is_none(), "{method}: {v}");
        v["result"].clone()
    }
    /// The problems of a file, once the server has told them again.
    fn problems_of(&mut self, file: &str) -> Vec<String> {
        self.problems.remove(file);
        while !self.problems.contains_key(file) {
            self.next();
        }
        self.problems[file].as_array().unwrap().iter().map(|d| format!("{}:{} {}", d["range"]["start"]["line"], d["range"]["start"]["character"], d["code"].as_str().unwrap())).collect()
    }
}

/// Where a `^` stands in a text, and the text without it.
fn marked(text: &str) -> (String, Value) {
    let i = text.find('^').unwrap();
    let line = text[..i].matches('\n').count();
    let column = text[..i].rsplit('\n').next().unwrap().encode_utf16().count();
    (text.replacen('^', "", 1), json!({"line": line, "character": column}))
}
/// The position of the first place where a word stands, moved into the word by one.
fn on(text: &str, word: &str) -> Value {
    let i = text.find(word).unwrap_or_else(|| panic!("{word} in {text}")) + 1;
    marked(&format!("{}^{}", &text[..i], &text[i..])).1
}

const BOOKS: &str = "//! Books.\n\n/// Something to read.\npub struct Book {\n    pub title: String,\n    pages: u32,\n}\n\nimpl Book {\n    /// One without a title.\n    pub fn new(pages: u32) -> Book {\n        return Book(title: String.new(), pages: pages);\n    }\n\n    /// How long it is.\n    pub fn length(&self) -> u32 {\n        return self.pages;\n    }\n}\n";
const MAIN: &str = "use shop.books.Book;\n\nfn main() {\n    let b: Book = Book.new(3);\n    let count: u32 = b.length() + 1;\n    let more = fn [count] (n: u32) -> u32 {\n        return count + n;\n    };\n    assert(more(1) == 5);\n    assert(count == 4 and b.title.is_empty());\n}\n";

#[test]
fn an_editor_gets_what_it_asks_for() {
    let p = Place::new("lsp");
    p.write("shop/opoka.toml", "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nlanguage = \"0.1\"\nkind = \"executable\"\nunsafe = false\n");
    p.write("shop/src/main.op", MAIN);
    p.write("shop/src/books.op", BOOKS);
    let root = std::fs::canonicalize(&p.0).unwrap();
    let uri = |f: &str| format!("file://{}/shop/src/{f}", root.display());
    let mut e = Editor::new(&p);
    let doc = |f: &str| json!({"uri": uri(f)});
    e.tell("textDocument/didOpen", json!({"textDocument": {"uri": uri("main.op"), "languageId": "opoka", "version": 1, "text": MAIN}}));
    assert_eq!(e.problems_of("main.op"), Vec::<String>::new());

    // What names are, and where they come from.
    let at = |f: &str, text: &str, word: &str| json!({"textDocument": doc(f), "position": on(text, word)});
    let hover = |e: &mut Editor, word: &str| e.ask("textDocument/hover", at("main.op", MAIN, word))["contents"]["value"].as_str().unwrap_or("").to_string();
    assert!(hover(&mut e, "Book.new").contains("pub struct Book {") && hover(&mut e, "Book.new").contains("Something to read."));
    assert!(hover(&mut e, "length").contains("pub fn length(&self) -> u32") && hover(&mut e, "length").contains("How long it is."));
    assert!(hover(&mut e, "count").contains("count: u32"), "{}", hover(&mut e, "count"));
    assert!(hover(&mut e, "title").contains("pub title: String"));
    assert!(hover(&mut e, "is_empty").contains("fn is_empty"));
    let place = e.ask("textDocument/definition", at("main.op", MAIN, "new(3)"));
    assert_eq!((place["uri"].as_str().unwrap(), place["range"]["start"]["line"].as_u64()), (uri("books.op").as_str(), Some(10)));
    let place = e.ask("textDocument/definition", at("main.op", MAIN, "is_empty"));
    let file = place["uri"].as_str().unwrap().strip_prefix("file://").unwrap();
    let line = place["range"]["start"]["line"].as_u64().unwrap() as usize;
    assert!(file.ends_with("alloc/string.op") && std::fs::read_to_string(file).unwrap().lines().nth(line).unwrap().contains("fn is_empty"), "{place}");

    // Everything that uses something, in all files, and through closures.
    let all = e.ask("textDocument/references", at("books.op", BOOKS, "Book {"));
    let count = |f: &str| all.as_array().unwrap().iter().filter(|r| r["uri"] == uri(f)).count();
    assert_eq!((count("main.op"), count("books.op")), (3, 4), "{all}");
    assert_eq!(e.ask("textDocument/documentHighlight", at("main.op", MAIN, "count")).as_array().unwrap().len(), 4);

    // New names, everywhere, and only if the program stays right.
    let rename = |word: &str, new: &str| json!({"textDocument": doc("main.op"), "position": on(MAIN, word), "newName": new});
    let edits = e.ask("textDocument/rename", rename("length", "size"));
    assert_eq!((edits["changes"][uri("main.op")].as_array().unwrap().len(), edits["changes"][uri("books.op")].as_array().unwrap().len()), (1, 1), "{edits}");
    for (word, new, why) in [("count", "Count", "lower_snake_case"), ("count", "b", "cannot be the name"), ("is_empty", "empty", "another package")] {
        let r = e.answer("textDocument/rename", rename(word, new));
        assert!(r["error"]["message"].as_str().unwrap_or("").contains(why), "{word} -> {new}: {r}");
    }

    // Fields behind `self`, and the word in a constructor.
    let all = e.ask("textDocument/references", at("books.op", BOOKS, "pages: u32,"));
    assert_eq!(all.as_array().unwrap().iter().map(|r| r["range"]["start"]["line"].as_u64().unwrap()).collect::<Vec<_>>(), [5, 11, 16], "{all}");

    let symbols = e.ask("textDocument/documentSymbol", json!({"textDocument": doc("books.op")}));
    assert_eq!(symbols[1]["children"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect::<Vec<_>>(), ["new", "length"], "{symbols}");
    let found = e.ask("workspace/symbol", json!({"query": "LENG"}));
    assert_eq!((found[0]["name"].as_str(), found[0]["containerName"].as_str()), (Some("length"), Some("shop.books.Book.length")), "{found}");

    // Somebody writes something wrong. What is written counts, and not the file.
    let line = json!({"start": {"line": 3, "character": 27}, "end": {"line": 3, "character": 28}});
    e.tell("textDocument/didChange", json!({"textDocument": {"uri": uri("main.op"), "version": 2}, "contentChanges": [{"range": line, "text": "\"\u{1d11e}\" && b"}]}));
    assert_eq!(e.problems_of("main.op"), ["3:32 LEX-18"]);
    let actions = e.ask("textDocument/codeAction", json!({"textDocument": doc("main.op"), "range": {"start": {"line": 3, "character": 32}, "end": {"line": 3, "character": 32}}, "context": {"diagnostics": []}}));
    assert_eq!((actions[0]["title"].as_str(), actions[0]["isPreferred"].as_bool()), (Some("write `and`"), Some(true)), "{actions}");
    assert_eq!(actions[0]["edit"]["changes"][uri("main.op")][0]["range"], json!({"start": {"line": 3, "character": 32}, "end": {"line": 3, "character": 34}}));
    assert!(actions.as_array().unwrap().iter().any(|a| a["kind"] == "source.fixAll"), "{actions}");

    // A remark, once there are no errors.
    let text = MAIN.replace("let b:", "var b:").replace("    assert(more(1) == 5);", "  assert( more(1) == 5 ) ;");
    e.tell("textDocument/didChange", json!({"textDocument": {"uri": uri("main.op"), "version": 3}, "contentChanges": [{"text": text}]}));
    assert_eq!(e.problems_of("main.op"), ["3:8 LNT-3"]);
    let form = e.ask("textDocument/formatting", json!({"textDocument": doc("main.op"), "options": {}}));
    assert_eq!(form[0]["newText"].as_str().unwrap(), MAIN.replace("let b:", "var b:"));

    assert_eq!(e.answer("textDocument/nothing", json!({}))["error"]["code"], -32601);
    e.ask("shutdown", Value::Null);
    e.tell("exit", Value::Null);
    assert!(e.server.wait().unwrap().success());
}

#[test]
fn unfinished_names_are_completed() {
    let p = Place::new("lsp-complete");
    p.write("m.op", "");
    let uri = format!("file://{}/m.op", std::fs::canonicalize(&p.0).unwrap().display());
    let mut e = Editor::new(&p);
    let head = "use core.cmp.Ordering;\n\nenum Shape {\n    circle(radius: u32),\n    point,\n}\n\nstruct Pair {\n    left: u32,\n    right: Vec[u32],\n}\n\nimpl Pair {\n    fn new() -> Pair {\n        return Pair(left: 1, right: Vec.new());\n    }\n\n    fn sum(&self) -> u32 {\n        return self.left;\n    }\n}\n\n";
    let mut version = 0;
    let mut names = |e: &mut Editor, body: &str| {
        let (text, position) = marked(&if body.starts_with("use ") { format!("{body}\n{head}") } else { format!("{head}fn main() {{\n    let pair: Pair = Pair.new();\n{body}\n}}\n") });
        version += 1;
        if version == 1 {
            e.tell("textDocument/didOpen", json!({"textDocument": {"uri": uri, "languageId": "opoka", "version": 1, "text": text}}));
        } else {
            e.tell("textDocument/didChange", json!({"textDocument": {"uri": uri, "version": version}, "contentChanges": [{"text": text}]}));
        }
        let r = e.ask("textDocument/completion", json!({"textDocument": {"uri": uri}, "position": position}));
        r.as_array().unwrap().iter().map(|c| c["label"].as_str().unwrap().to_string()).collect::<Vec<_>>()
    };
    let has = |all: &[String], wanted: &[&str], not: &[&str]| {
        assert!(wanted.iter().all(|w| all.iter().any(|a| a == w)) && !not.iter().any(|w| all.iter().any(|a| a == w)), "wants {wanted:?} and not {not:?}: {all:?}");
    };
    has(&names(&mut e, "    pair.^"), &["left", "right", "sum"], &["new", "Pair"]);
    has(&names(&mut e, "    let n: u32 = pair.right.span().fi^"), &["first", "len", "iter"], &["push"]);
    has(&names(&mut e, "    pair.right.p^\n    let after: u32 = 1;"), &["push", "pop", "len"], &["left"]);
    has(&names(&mut e, "    let n: u32 = 7_u32.^;"), &["wrapping_add", "pow", "leading_zeros"], &["unsigned_abs"]);
    has(&names(&mut e, "    let s: Shape = Shape.^"), &["circle", "point"], &["radius"]);
    has(&names(&mut e, "    let p: Pair = Pair.^"), &["new"], &["sum", "left"]);
    has(&names(&mut e, "    let n: u32 = u32.^"), &["from", "MAX", "truncate"], &[]);
    has(&names(&mut e, "    pa^"), &["pair", "Pair", "main", "Ordering", "Vec", "return"], &["left"]);
    has(&names(&mut e, "use core.^"), &["option", "math", "cmp"], &["sys", "std"]);
    has(&names(&mut e, "use core.cmp.^"), &["Ordering", "Ord"], &["core"]);
    has(&names(&mut e, "use ^"), &["core", "std", "json"], &["option"]);
    assert!(names(&mut e, "    // pair.^").is_empty());
}
