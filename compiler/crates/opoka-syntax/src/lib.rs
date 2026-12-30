//! Syntax of OP-Text: the lexer (chapter 02), the table-driven LL(1) parser (chapter 03) and the
//! canonical printer (CAN rules).

pub mod canonical;
pub mod cfg;
pub mod check;
pub mod comments;
pub mod decl;
pub mod derive;
pub mod edit;
pub mod form;
pub mod generated;
pub mod hints;
pub mod layout;
pub mod lexer;
mod macros;
pub mod names;
pub mod parser;
pub mod print;
pub mod repair;
pub mod scope;
pub mod tree;
pub mod undefined;

/// Parses a module and builds its tree (chapter 13), requiring that it has no syntax error and
/// breaks no rule the builder checks. The error is `line:col: message`.
pub fn module(text: &str) -> Result<opoka_tree::Node, String> {
    let parsed = parser::parse(text);
    if let Some(e) = parsed.first_error() {
        return Err(e);
    }
    let built = tree::build(&parsed, text);
    if let Some(i) = built.issues.first() {
        return Err(i.to_string());
    }
    Ok(built.root)
}

/// FNV-1a, 64 bits, as `opspec.py` computes it. Used to detect a stale generated table.
pub fn fnv1a64(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3))
}

#[cfg(test)]
mod tests {
    #[test]
    fn generated_table_matches_the_grammar() {
        let grammar = include_bytes!("../../../../specification/grammar/opoka.ebnf");
        assert_eq!(
            super::fnv1a64(grammar),
            super::generated::GRAMMAR_FNV1A64,
            "generated.rs is stale: run `python3 specification/tools/opspec.py rust-table`"
        );
    }
}
