//! Canonical trees (REP-6) and the decoders that require them (REP-14).

use crate::{module, print, tree};
use opoka_tree::{Kind, Node, CAT_EXPR, CAT_ITEM, CAT_PATTERN, CAT_STMT, CAT_TYPE};

/// The grammar rule that a node of `kind` is parsed from when it stands alone, as in an edit
/// (REP-16). Kinds that are only parts of other nodes have none.
pub fn fragment_rule(kind: Kind) -> Option<&'static str> {
    if kind == Kind::Error {
        None
    } else if CAT_ITEM.contains(&kind) {
        Some("item")
    } else if kind == Kind::AssocType {
        Some("trait_member")
    } else if CAT_STMT.contains(&kind) {
        Some("stmt")
    } else if CAT_EXPR.contains(&kind) {
        Some("expr")
    } else if CAT_TYPE.contains(&kind) {
        Some("type")
    } else if CAT_PATTERN.contains(&kind) {
        Some("pattern")
    } else {
        None
    }
}

/// Checks that a tree is canonical: it passes validation, and printing and parsing it gives it
/// back (REP-6). Only modules and nodes with a fragment rule can be printed and parsed alone, so
/// other roots, and trees with error nodes (REP-19), are checked against the schema only.
pub fn check(t: &Node) -> Result<(), String> {
    t.validate()?;
    if t.has_errors() {
        return Ok(());
    }
    let back = if t.kind == Kind::File {
        module(&print::print(t))?
    } else {
        let Some(rule) = fragment_rule(t.kind) else { return Ok(()) };
        tree::build_fragment(rule, &print::print_fragment(t)).map_err(|e| e.to_string())?
    };
    match t.difference(&back) {
        None => Ok(()),
        Some(d) => Err(format!("the tree is not canonical (REP-6): printing and parsing it changes {d}")),
    }
}

/// Decodes an OP-JSON document and requires its tree to be canonical.
pub fn decode_json(text: &str) -> Result<Node, String> {
    let t = opoka_tree::json::decode(text).map_err(|e| e.to_string())?;
    check(&t)?;
    Ok(t)
}

/// Decodes an OP-Bin file and requires its tree to be canonical.
pub fn decode_bin(bytes: &[u8]) -> Result<Node, String> {
    let t = opoka_tree::bin::decode(bytes).map_err(|e| e.to_string())?;
    check(&t)?;
    Ok(t)
}
