//! The lints: names and numbers for what is allowed and most likely not meant. `docs/LINTS.md` explains them, and
//! the crate `opoka-lint` finds them.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Off,
    Warning,
    Error,
}

impl Level {
    pub fn named(name: &str) -> Option<Level> {
        Some(match name {
            "off" => Level::Off,
            "warning" => Level::Warning,
            "error" => Level::Error,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Level::Off => "off",
            Level::Warning => "warning",
            Level::Error => "error",
        }
    }
}

pub struct Lint {
    pub code: &'static str,
    pub name: &'static str,
    /// If nobody says anything else.
    pub level: Level,
    pub what: &'static str,
}

const fn lint(code: &'static str, name: &'static str, level: Level, what: &'static str) -> Lint {
    Lint { code, name, level, what }
}

pub const LINTS: &[Lint] = &[
    lint("LNT-1", "unused_import", Level::Warning, "an import that nothing uses"),
    lint("LNT-2", "unused_variable", Level::Warning, "a variable or a parameter that nothing reads"),
    lint("LNT-3", "needless_var", Level::Warning, "a `var` that never changes"),
    lint("LNT-4", "unused_item", Level::Warning, "a private declaration that nothing leads to"),
    lint("LNT-5", "needless_effect", Level::Warning, "an effect that a function declares and does not have"),
    lint("LNT-6", "unreachable_code", Level::Warning, "statements that nothing leads to"),
    lint("LNT-7", "needless_clone", Level::Warning, "a clone of something that is copied anyway"),
    lint("LNT-8", "needless_test", Level::Warning, "`x == true`, or `while true`"),
    lint("LNT-9", "ignored_failure", Level::Warning, "a handler that does nothing about a failure"),
    lint("LNT-10", "always_traps", Level::Warning, "a check that fails whenever it is reached"),
    lint("LNT-11", "same_operands", Level::Warning, "an operator with the same thing on both sides"),
    lint("LNT-12", "same_branches", Level::Warning, "an `if` that does the same either way"),
    lint("LNT-13", "endless_recursion", Level::Warning, "a function that calls itself whatever happens"),
    lint("LNT-14", "known_condition", Level::Warning, "a condition that is always true, or never"),
    lint("LNT-15", "weak_reason", Level::Warning, "unsafe code that does not say why it is sound"),
    lint("LNT-16", "hole", Level::Warning, "a `todo` that is left"),
    lint("LNT-17", "deprecated", Level::Warning, "a use of something that has a better replacement"),
    lint("LNT-18", "float_equality", Level::Off, "`==` between floats"),
    lint("LNT-19", "missing_docs", Level::Off, "a public declaration without a comment"),
];
