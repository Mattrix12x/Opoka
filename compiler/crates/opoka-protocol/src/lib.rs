//! The AI Interaction Protocol (chapter 14, TD-020): JSON-RPC 2.0, one message per line, over any
//! pair of streams. The server keeps a workspace of modules in memory. It does not touch files or
//! the network, and the same requests always give the same responses.

use serde_json::{json, Map, Value};
use std::io::{BufRead, Write};

mod methods;
mod run;
pub mod workspace;

pub use methods::{call, guide, no_guide, Method, Param, Type, CHECKED, GUIDES, METHODS, UNCHECKED};
pub use workspace::Workspace;

/// The version of the protocol (PRO-2).
pub const VERSION: &str = "0.1";

/// The longest message the server reads, in bytes (PRO-1).
pub const MAX_MESSAGE: usize = 64 << 20;

/// An error response (PRO-4).
#[derive(Debug)]
pub struct Error {
    pub code: i64,
    pub message: String,
    pub data: Option<Value>,
}

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
/// A module, declaration or node does not exist.
pub const NOT_FOUND: i64 = -32001;
/// The request was understood, and nothing was changed, because its text or edits have errors.
pub const REFUSED: i64 = -32002;

impl Error {
    pub fn new(code: i64, message: impl Into<String>) -> Error {
        Error { code, message: message.into(), data: None }
    }
    pub fn json(&self) -> Value {
        let mut e = json!({"code": self.code, "message": self.message});
        if let Some(d) = &self.data {
            e["data"] = d.clone();
        }
        e
    }
}

/// Handles one message. The result is the response, or `None` for a notification.
pub fn handle(ws: &mut Workspace, line: &str) -> Option<String> {
    let message: Value = match serde_json::from_str(line) {
        Ok(m) => m,
        Err(e) => return Some(respond(&Value::Null, Err(Error::new(PARSE_ERROR, format!("not JSON: {e}"))))),
    };
    let invalid = |id: &Value, m: &str| Some(respond(id, Err(Error::new(INVALID_REQUEST, m))));
    let Some(m) = message.as_object() else {
        return invalid(&Value::Null, "a message is one JSON object; batches are not supported, write one request per line");
    };
    let id = m.get("id");
    let known = id.filter(|i| i.is_string() || i.is_number() || i.is_null());
    if id.is_some() && known.is_none() {
        return invalid(&Value::Null, "`id` must be a string or a number");
    }
    let to = known.unwrap_or(&Value::Null);
    if m.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return invalid(to, "`jsonrpc` must be \"2.0\"");
    }
    let Some(method) = m.get("method").and_then(Value::as_str) else {
        return invalid(to, "`method` must be a string");
    };
    let empty = Map::new();
    let result = match m.get("params") {
        None => call(ws, method, &empty),
        Some(Value::Object(p)) => call(ws, method, p),
        Some(_) => Err(Error::new(INVALID_PARAMS, "`params` must be an object; parameters are passed by name")),
    };
    id.map(|id| respond(id, result))
}

/// A response line. Results arrive as JSON text, because a tree is written by its own encoder.
fn respond(id: &Value, result: Result<String, Error>) -> String {
    match result {
        Ok(r) => format!(r#"{{"jsonrpc":"2.0","id":{id},"result":{r}}}"#),
        Err(e) => format!(r#"{{"jsonrpc":"2.0","id":{id},"error":{}}}"#, e.json()),
    }
}

/// Reads messages until the input ends, and answers them in order.
pub fn serve(mut input: impl BufRead, mut output: impl Write, store: Option<opoka_query::Store>) -> std::io::Result<()> {
    let mut ws = Workspace { store, ..Workspace::default() };
    let mut line = Vec::new();
    loop {
        line.clear();
        let read = std::io::Read::take(&mut input, MAX_MESSAGE as u64 + 1).read_until(b'\n', &mut line)?;
        if read == 0 {
            return Ok(());
        }
        let response = if line.len() > MAX_MESSAGE {
            // Skip the rest of the line, then go on.
            while line.last() != Some(&b'\n') {
                line.clear();
                if std::io::Read::take(&mut input, 1 << 16).read_until(b'\n', &mut line)? == 0 {
                    break;
                }
            }
            Some(respond(&Value::Null, Err(Error::new(INVALID_REQUEST, format!("a message is at most {MAX_MESSAGE} bytes long")))))
        } else {
            match std::str::from_utf8(&line) {
                Ok(text) if text.trim().is_empty() => None,
                Ok(text) => handle(&mut ws, text),
                Err(_) => Some(respond(&Value::Null, Err(Error::new(PARSE_ERROR, "the message is not UTF-8")))),
            }
        };
        if let Some(r) = response {
            writeln!(output, "{r}")?;
            output.flush()?;
        }
    }
}
