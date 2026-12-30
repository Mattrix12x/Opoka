//! What stands for the macros of Rust. Agents write them out of habit, and each has one form here that means the same.

use crate::lexer::Token;
use opoka_diag::{Fix, Grade, Replacement};

/// The call `name!(..)` or `name![..]` whose `!` is the token `i`, as Opoka writes it.
pub fn call(text: &str, tokens: &[Token], i: usize) -> Option<Fix> {
    let kind = |k: usize| tokens.get(k).map_or("EOF", |t| t.kind_name());
    let name = tokens.get(i.checked_sub(1)?)?;
    let mut depth = 0;
    let close = (i + 1..tokens.len()).find(|&k| {
        depth += matches!(kind(k), "(" | "[" | "{") as i32 - matches!(kind(k), ")" | "]" | "}") as i32;
        depth <= 0
    })?;
    if close == i + 1 || !matches!(kind(i + 1), "(" | "[") {
        return None;
    }
    // The arguments, and whether `;` stands between them.
    let (mut args, mut from, mut depth, mut repeats) = (Vec::new(), i + 2, 0, false);
    for k in i + 2..=close {
        let ends = depth == 0 && (k == close || matches!(kind(k), "," | ";"));
        depth += matches!(kind(k), "(" | "[" | "{") as i32 - matches!(kind(k), ")" | "]" | "}") as i32;
        if ends {
            repeats |= kind(k) == ";" && k != close;
            if k > from {
                args.push((from, k));
            }
            from = k + 1;
        }
    }
    let slice = |a: &(usize, usize)| &text[tokens[a.0].start..tokens[a.1 - 1].end];
    let written: Vec<&str> = args.iter().map(slice).collect();
    // A single name, number or call needs no parentheses in a comparison.
    let part = |a: &(usize, usize)| {
        let mut depth = 0;
        let simple = (a.0..a.1).all(|k| {
            depth += matches!(kind(k), "(" | "[") as i32 - matches!(kind(k), ")" | "]") as i32;
            depth > 0 || matches!(kind(k), "IDENT" | "INT" | "FLOAT" | "STRING" | "CHAR" | "." | "," | ")" | "]" | "&" | "*" | "+" | "-" | "/" | "self" | "true" | "false")
        });
        if simple { slice(a).to_string() } else { format!("({})", slice(a)) }
    };
    let is_text = |k: usize| args.get(k).is_some_and(|a| a.1 == a.0 + 1 && kind(a.0) == "STRING");
    let formatted = |first: usize, end: &str| if args.len() == first { Some(format!("\"{end}\"")) } else if is_text(first) { interpolated(written[first], &written[first + 1..], end) } else { None };
    let new = match (name.text.as_str(), args.len()) {
        ("println" | "print" | "eprintln" | "eprint", _) => format!("io.{}({})", name.text, formatted(0, "")?),
        ("format", 1..) => format!("String.format({})", formatted(0, "")?),
        ("write", 2..) => format!("{}.write({})", written[0], formatted(1, "")?),
        ("writeln", 1..) => format!("{}.write({})", written[0], formatted(1, "\\n")?),
        ("panic" | "unreachable" | "todo" | "unimplemented", 0) => format!("trap(\"{}\")", name.text),
        ("panic" | "unreachable" | "todo" | "unimplemented", 1) if is_text(0) && !written[0].contains(['{', '}']) => format!("trap({})", written[0]),
        ("assert" | "debug_assert", 1) => format!("assert({})", written[0]),
        ("assert_eq" | "debug_assert_eq", 2) => format!("assert({} == {})", part(&args[0]), part(&args[1])),
        ("assert_ne" | "debug_assert_ne", 2) => format!("assert({} != {})", part(&args[0]), part(&args[1])),
        ("matches", 2) if (args[1].0..args[1].1).all(|k| kind(k) != "if") => format!("({} is {})", part(&args[0]), written[1]),
        ("vec", 0) => "Vec.new()".into(),
        ("vec", 2) if repeats => format!("Vec.filled({}, {})", written[1], written[0]),
        ("vec", _) if !repeats => format!("Vec.from([{}])", written.join(", ")),
        _ => return None,
    };
    let title = format!("write `{}`", if new.len() > 60 || new.contains('\n') { format!("{}(..)", new.split('(').next().unwrap_or("")) } else { new.clone() });
    Some(Fix { title, grade: Grade::Auto, replace: vec![Replacement { start: name.start, end: tokens[close].end, text: new }] })
}

/// `"{} is {:02}", a, b` as an f-string, or as a plain text if nothing stands in it.
fn interpolated(literal: &str, args: &[&str], end: &str) -> Option<String> {
    let inside = literal.strip_prefix('"')?.strip_suffix('"')?;
    let (mut out, mut rest, mut next, mut used, mut places) = (String::new(), inside, 0, vec![false; args.len()], 0);
    while let Some(at) = rest.find(['{', '}']) {
        out += &rest[..at];
        let here = &rest[at..];
        if here.starts_with("{{") || here.starts_with("}}") {
            out += &here[..2];
            rest = &here[2..];
            continue;
        }
        let stop = here.strip_prefix('{')?.find('}')? + 1;
        let (name, spec) = here[1..stop].split_once(':').unwrap_or((&here[1..stop], ""));
        let name = name.trim();
        let value = if name.is_empty() {
            next += 1;
            used[..].get_mut(next - 1).map(|u| *u = true)?;
            args[next - 1]
        } else if let Ok(k) = name.parse::<usize>() {
            used[..].get_mut(k).map(|u| *u = true)?;
            args[k]
        } else if let Some(k) = args.iter().position(|a| a.split_once('=').is_some_and(|x| x.0.trim() == name && !x.1.starts_with('='))) {
            used[k] = true;
            args[k].split_once('=')?.1.trim()
        } else {
            name
        };
        // Everything that can be printed is printed in one way, so `?` means nothing here. Widths from arguments do not exist.
        let spec = spec.trim_end_matches('?').trim_end_matches('#');
        if value.contains(['{', '}', '\n']) || spec.contains(['$', '#']) {
            return None;
        }
        out += &if spec.is_empty() { format!("{{{value}}}") } else { format!("{{{value}:{spec}}}") };
        places += 1;
        rest = &here[stop + 1..];
    }
    if used.contains(&false) {
        return None;
    }
    out = out + rest + end;
    // Without places, doubled braces are single ones.
    Some(if places > 0 || out.contains(['{', '}']) { format!("f\"{out}\"") } else { format!("\"{out}\"") })
}
