//! Programs in comments. A block between ```` ```opoka ```` and ```` ``` ```` is an example that has to work.

use crate::{describe, Item, Module, Source};

/// An example, as a module that has it as a test.
#[derive(Debug, PartialEq, Eq)]
pub struct Example {
    /// Whose comment it is in, with a number.
    pub name: String,
    pub module: String,
    pub text: String,
    /// Whether it is only checked, because it says `check` behind `opoka`.
    pub only_check: bool,
}

pub fn of(s: &Source) -> Vec<Example> {
    fn item(i: &Item, module: &Module, out: &mut Vec<Example>) {
        blocks(&i.about, &i.path, module, out);
        i.members.iter().for_each(|m| item(m, module, out));
    }
    let m = describe(s);
    let mut out = Vec::new();
    blocks(&m.about, &m.path, &m, &mut out);
    m.items.iter().for_each(|i| item(i, &m, &mut out));
    out
}

fn blocks(about: &str, path: &str, of: &Module, out: &mut Vec<Example>) {
    let mut lines = about.lines();
    let mut count = 0;
    while let Some(l) = lines.next() {
        let Some(kind) = l.trim_start().strip_prefix("```") else { continue };
        let body: Vec<&str> = lines.by_ref().take_while(|l| !l.trim_start().starts_with("```")).collect();
        if kind.split_whitespace().next() != Some("opoka") {
            continue;
        }
        count += 1;
        out.push(Example { name: format!("{path} example {count}"), module: of.path.clone(), text: whole(&body, of), only_check: kind.split_whitespace().any(|w| w == "check") });
    }
}

/// Makes a module out of an example. If it has no functions of its own, it is the body of one. It can use what the
/// module offers that it belongs to, without an import.
fn whole(body: &[&str], of: &Module) -> String {
    let (uses, rest): (Vec<&str>, Vec<&str>) = body.iter().partition(|l| l.starts_with("use "));
    let known: Vec<&str> = uses.iter().filter_map(|u| u.trim_end_matches(';').rsplit(['.', ' ']).next()).collect();
    let text = rest.join("\n");
    let mut head: Vec<String> = uses.iter().map(|u| u.to_string()).collect();
    let word = |name: &str| text.match_indices(name).any(|(i, _)| {
        let edge = |c: Option<char>| !c.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.');
        edge(text[..i].chars().next_back()) && !text[i + name.len()..].chars().next().is_some_and(|c| c.is_alphanumeric() || c == '_')
    });
    let import = |path: &str, head: &mut Vec<String>| {
        let name = path.rsplit('.').next().unwrap_or(path);
        if !known.contains(&name) && word(name) && path.contains('.') {
            head.push(format!("use {path};"));
        }
    };
    of.items.iter().filter(|i| i.kind != "methods of").for_each(|i| import(&i.path, &mut head));
    import(&of.path, &mut head);
    head.sort();
    head.dedup();
    let declares = rest.iter().any(|l| ["fn ", "struct ", "enum ", "impl ", "impl[", "trait ", "@", "const ", "extern "].iter().any(|k| l.starts_with(k)));
    let head = if head.is_empty() { String::new() } else { head.join("\n") + "\n\n" };
    if declares {
        return format!("{head}{}\n", text.trim());
    }
    let indented: String = text.trim().lines().map(|l| if l.is_empty() { "\n".into() } else { format!("    {l}\n") }).collect();
    format!("{head}@test\nfn example() effects [alloc, block, io, trap] {{\n{indented}}}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn examples_become_programs() {
        let text = "//! About.\n\n/// Adds.\n///\n/// ```opoka\n/// use core.cmp.Ordering;\n/// assert(add(1, 2) == 3);\n/// ```\n///\n/// ```text\n/// no program\n/// ```\npub fn add(a: u32, b: u32) -> u32 {\n    return a + b;\n}\n";
        let all = of(&Source { path: "a.sums", text });
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].name.as_str(), all[0].only_check), ("a.sums.add example 1", false));
        assert_eq!(all[0].text, "use a.sums.add;\nuse core.cmp.Ordering;\n\n@test\nfn example() effects [alloc, block, io, trap] {\n    assert(add(1, 2) == 3);\n}\n");
    }
}
