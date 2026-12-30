//! The server against chapter 14: its conversations, its table of methods, and odd input.

use opoka_protocol::{handle, serve, Type, Workspace, METHODS};
use serde_json::{json, Value};
use std::path::PathBuf;

fn specification() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../specification")
}

/// Where `got` lacks something that `want` has (PRO-19).
fn mismatch(want: &Value, got: &Value, at: &str) -> Option<String> {
    match (want, got) {
        (Value::Object(w), Value::Object(g)) => w.iter().find_map(|(k, v)| match g.get(k) {
            None => Some(format!("{at}.{k} is missing")),
            Some(x) => mismatch(v, x, &format!("{at}.{k}")),
        }),
        (Value::Array(w), Value::Array(g)) if w.len() == g.len() => {
            w.iter().zip(g).enumerate().find_map(|(i, (w, g))| mismatch(w, g, &format!("{at}[{i}]")))
        }
        _ => (want != got).then(|| format!("{at} is {got}, expected {want}")),
    }
}

#[test]
fn the_server_plays_every_conversation() {
    let mut checked = 0;
    let mut problems = Vec::new();
    for entry in std::fs::read_dir(specification().join("protocol")).unwrap() {
        let path = entry.unwrap().path();
        let mut ws = Workspace::default();
        let mut answer: Option<String> = None;
        for (i, line) in std::fs::read_to_string(&path).unwrap().lines().enumerate() {
            let step: Value = serde_json::from_str(line).unwrap();
            let place = format!("{}:{}", path.file_name().unwrap().to_string_lossy(), i + 1);
            if let Some(m) = step.get("send") {
                answer = handle(&mut ws, &m.to_string());
            } else if let Some(t) = step.get("send_text").and_then(Value::as_str) {
                answer = if t.is_empty() { None } else { handle(&mut ws, t) };
            } else if let Some(want) = step.get("expect") {
                checked += 1;
                let got = answer.take().map_or(Value::Null, |a| serde_json::from_str(&a).unwrap());
                problems.extend(mismatch(want, &got, "response").map(|m| format!("{place}: {m}")));
            } else if step.get("expect_none").is_some() {
                checked += 1;
                problems.extend(answer.take().map(|a| format!("{place}: answered {a}")));
            } else {
                assert!(step.get("note").is_some(), "{place}: unknown step");
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    assert!(checked > 60, "only {checked} responses were checked");
}

/// The chapter's table lists the methods and parameters that the server has, and no others.
#[test]
fn the_chapter_describes_the_methods() {
    let chapter = std::fs::read_to_string(specification().join("14-protocol.md")).unwrap();
    let table = chapter.split("**PRO-16.**").nth(1).unwrap().split("**PRO-17.**").next().unwrap();
    let words = |cell: &str| -> Vec<String> { cell.split('`').skip(1).step_by(2).map(str::to_string).collect() };
    let documented: Vec<(String, Vec<String>)> = table
        .lines()
        .filter(|l| l.starts_with("| `"))
        .map(|l| {
            let cells: Vec<&str> = l.split('|').collect();
            (words(cells[1])[0].clone(), words(cells[2]))
        })
        .collect();
    let mut actual: Vec<(String, Vec<String>)> = METHODS
        .iter()
        .map(|m| (m.name.to_string(), m.params.iter().map(|p| format!("{}{}", p.name, if p.required { "" } else { "?" })).collect()))
        .collect();
    let mut documented_sorted = documented.clone();
    documented_sorted.sort();
    actual.sort();
    assert_eq!(documented_sorted, actual);
}

/// Every request that `describe` calls valid is understood, and every method answers with JSON.
#[test]
fn descriptions_match_the_methods() {
    let mut ws = Workspace::default();
    let d: Value = serde_json::from_str(&handle(&mut ws, r#"{"jsonrpc":"2.0","id":1,"method":"describe"}"#).unwrap()).unwrap();
    let methods = d["result"]["methods"].as_array().unwrap();
    assert_eq!(methods.len(), METHODS.len());
    for m in METHODS {
        let schema = &methods.iter().find(|x| x["name"] == m.name).unwrap()["params"];
        assert_eq!(schema["additionalProperties"], false);
        // One request with every required parameter, of the type that the schema gives.
        let params: serde_json::Map<String, Value> = m
            .params
            .iter()
            .filter(|p| p.required)
            .map(|p| {
                let v = match p.ty {
                    Type::Text => json!("a"),
                    Type::Number => json!(1),
                    Type::Flag => json!(false),
                    Type::Edits => json!([]),
                    Type::OneOf(words) => json!(words[0]),
                };
                (p.name.to_string(), v)
            })
            .collect();
        let request = json!({"jsonrpc": "2.0", "id": 2, "method": m.name, "params": params}).to_string();
        let answer: Value = serde_json::from_str(&handle(&mut ws, &request).unwrap()).unwrap();
        let code = answer["error"]["code"].as_i64().unwrap_or(0);
        // `apply_edits` needs one of two optional parameters.
        assert!(code != -32602 || m.name == "apply_edits", "{}: {answer}", m.name);
        assert!(code != -32601 && code != -32600, "{}: {answer}", m.name);
    }
}

#[test]
fn odd_input_does_not_stop_the_server() {
    let mut input = b"\xff\xfe\n\n  \n".to_vec();
    input.extend(vec![b'x'; (64 << 20) + 10]);
    input.extend(b"\n{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"close\",\"params\":{\"module\":\"a\"}}");
    let mut output = Vec::new();
    serve(&input[..], &mut output, None).unwrap();
    let codes: Vec<i64> = String::from_utf8(output).unwrap().lines().map(|l| serde_json::from_str::<Value>(l).unwrap()["error"]["code"].as_i64().unwrap()).collect();
    assert_eq!(codes, [-32700, -32600, -32001]);
}
