//! Diagnostics as SARIF 2.1.0, the form that code hosts and other tools read.

use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Makes a log out of the diagnostics of a result of `check` or `lint`.
pub fn log(result: &Value) -> Value {
    let none = Vec::new();
    let found = result["diagnostics"].as_array().unwrap_or(&none);
    let mut rules: BTreeMap<&str, Value> = BTreeMap::new();
    let results: Vec<Value> = found
        .iter()
        .map(|d| {
            let code = d["code"].as_str().unwrap_or("");
            rules.entry(code).or_insert_with(|| {
                let lint = opoka_diag::lint::LINTS.iter().find(|l| l.code == code);
                let text = opoka_diag::explain::explain(code).map_or_else(|| code.to_string(), |e| e.rule);
                json!({"id": code, "name": lint.map_or(code, |l| l.name), "fullDescription": {"text": text}, "properties": {"category": d["category"]}})
            });
            let at = |start: &Value, end: &Value| json!({"byteOffset": start, "byteLength": end.as_u64().unwrap_or(0).saturating_sub(start.as_u64().unwrap_or(0))});
            let file = json!({"uri": d.get("file").unwrap_or(&d["module"])});
            let mut region = at(&d["span"]["start"], &d["span"]["end"]);
            region["startLine"] = d["span"]["line"].clone();
            region["startColumn"] = d["span"]["col"].clone();
            let mut message = d["message"].as_str().unwrap_or("").to_string();
            if let Some(hint) = d["hint"].as_str() {
                message += &format!(". Hint: {hint}");
            }
            let mut r = json!({
                "ruleId": code,
                "level": d["severity"],
                "message": {"text": message},
                "locations": [{"physicalLocation": {"artifactLocation": file, "region": region}}],
            });
            if let Some(decl) = d["decl"].as_str() {
                r["locations"][0]["logicalLocations"] = json!([{"fullyQualifiedName": decl}]);
            }
            if let Some(fixes) = d["fixes"].as_array() {
                r["fixes"] = fixes
                    .iter()
                    .map(|f| {
                        let parts: Vec<Value> = f["replace"].as_array().unwrap_or(&none).iter().map(|x| json!({"deletedRegion": at(&x["start"], &x["end"]), "insertedContent": {"text": x["text"]}})).collect();
                        json!({"description": {"text": f["title"]}, "artifactChanges": [{"artifactLocation": file, "replacements": parts}]})
                    })
                    .collect();
            }
            r
        })
        .collect();
    json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {"driver": {"name": "opc", "version": env!("CARGO_PKG_VERSION"), "rules": rules.into_values().collect::<Vec<_>>()}},
            "columnKind": "unicodeCodePoints",
            "results": results,
        }],
    })
}
