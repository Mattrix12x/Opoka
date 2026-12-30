//! Names of C as Opoka writes them (SYN-46): `z_stream` is the type `ZStream`, and `SDL_Init` the function `sdl_init`.

use opoka_syntax::generated::KEYWORDS;
use std::collections::{HashMap, HashSet};

/// The words of a name: `sqlite3_open_v2`, `XOpenDisplay` and `SDL_Init` have three, three and two.
fn words(name: &str) -> Vec<String> {
    let c: Vec<char> = name.chars().collect();
    let mut out = vec![String::new()];
    for i in 0..c.len() {
        let after_small = i > 0 && !c[i - 1].is_ascii_uppercase() && c[i - 1] != '_';
        let last_capital = i > 0 && c[i - 1].is_ascii_uppercase() && c.get(i + 1).is_some_and(char::is_ascii_lowercase);
        if c[i] == '_' || c[i].is_ascii_uppercase() && (after_small || last_capital) {
            out.push(String::new());
        }
        if c[i] != '_' {
            out.last_mut().expect("not empty").push(c[i].to_ascii_lowercase());
        }
    }
    out.retain(|w| !w.is_empty());
    out
}

pub fn camel(name: &str) -> String {
    let mut out = String::new();
    for w in words(name) {
        // A digit cannot begin a name, and two of them in a row would become one number.
        let first = w.chars().next().expect("not empty");
        if first.is_ascii_digit() && out.ends_with(|c: char| c.is_ascii_digit()) || out.is_empty() && first.is_ascii_digit() {
            out.push('N');
        }
        out.push(first.to_ascii_uppercase());
        out.push_str(&w[1..]);
    }
    match () {
        _ if out.is_empty() => "Nameless".into(),
        // Words of one letter that follow one another read as one: `a_b16` is `Ab16`.
        _ if out != name => camel(&out),
        _ => out,
    }
}

/// A name in small letters. One that C writes so already stays as it is.
pub fn snake(name: &str) -> String {
    let new = if name.contains(|c: char| c.is_ascii_uppercase()) { joined(name) } else { name.into() };
    usable(new)
}

pub fn upper(name: &str) -> String {
    let new = if name.contains(|c: char| c.is_ascii_lowercase()) { joined(name).to_ascii_uppercase() } else { name.into() };
    usable(new)
}

/// The words with `_` between them, and before them if the name begins so: `exit` and `_Exit` are two things.
fn joined(name: &str) -> String {
    let before = name.len() - name.trim_start_matches('_').len();
    "_".repeat(before) + &words(name).join("_")
}

/// A name that is a word of the language gets a `_` behind it.
fn usable(name: String) -> String {
    match name.as_str() {
        "" | "_" => "nameless".into(),
        n if KEYWORDS.contains(&n) => name + "_",
        n if n.starts_with(|c: char| c.is_ascii_digit()) => format!("n{n}"),
        _ => name,
    }
}

/// The names that are given. Two things of C never get the same one.
#[derive(Default)]
pub struct Names {
    taken: HashSet<String>,
    given: HashMap<String, String>,
    /// They are names of types, in which `_` has no place.
    types: bool,
}

impl Names {
    pub fn of_types() -> Names {
        Names { types: true, ..Names::default() }
    }
    /// Names that mean something in every module.
    pub fn reserve(&mut self, names: &[&str]) {
        self.taken.extend(names.iter().map(|n| n.to_string()));
    }
    /// The name of something that C calls `key`, made the first time from `wish`.
    pub fn get(&mut self, key: &str, wish: impl FnOnce() -> String) -> String {
        if let Some(n) = self.given.get(key) {
            return n.clone();
        }
        let wish = wish();
        let mut name = wish.clone();
        let mut n = 2;
        while !self.taken.insert(name.clone()) {
            let between = match wish.ends_with(|c: char| c.is_ascii_digit()) {
                true if self.types => "N",
                true => "_",
                false => "",
            };
            name = format!("{wish}{between}{n}");
            n += 1;
        }
        self.given.insert(key.into(), name.clone());
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_rules() {
        for (c, type_, function, constant) in [
            ("z_stream", "ZStream", "z_stream", "Z_STREAM"),
            ("SDL_Init", "SdlInit", "sdl_init", "SDL_INIT"),
            ("XOpenDisplay", "XOpenDisplay", "x_open_display", "X_OPEN_DISPLAY"),
            ("sqlite3_int64", "Sqlite3Int64", "sqlite3_int64", "SQLITE3_INT64"),
            ("uLong", "ULong", "u_long", "U_LONG"),
            ("_IO_FILE", "IoFile", "_io_file", "_IO_FILE"),
            ("_Exit", "Exit", "_exit", "_EXIT"),
            ("deflateInit2_", "DeflateInit2", "deflate_init2", "DEFLATE_INIT2"),
            ("match", "Match", "match_", "MATCH"),
            ("a_1_2", "A1N2", "a_1_2", "A_1_2"),
            ("a_b16", "Ab16", "a_b16", "A_B16"),
        ] {
            assert_eq!((camel(c).as_str(), snake(c).as_str(), upper(c).as_str()), (type_, function, constant), "{c}");
        }
        let mut names = Names::of_types();
        names.reserve(&["Ptr"]);
        assert_eq!(names.get("struct ptr", || camel("ptr")), "Ptr2");
        assert_eq!(names.get("struct a", || camel("a")), "A");
        assert_eq!(names.get("A", || camel("A")), "A2");
        assert_eq!(names.get("struct a", || unreachable!()), "A");
        assert_eq!((names.get("x", || "S0".into()), names.get("y", || "S0".into())), ("S0".into(), "S0N2".into()));
        let mut names = Names::default();
        assert_eq!((names.get("x", || "S0".into()), names.get("y", || "S0".into())), ("S0".into(), "S0_2".into()));
    }
}
