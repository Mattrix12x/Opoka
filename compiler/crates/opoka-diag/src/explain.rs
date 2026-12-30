//! Explanations of diagnostic codes. A code is a rule of the specification, so its explanation is
//! the text of that rule and the chapter examples that break it.

const CHAPTERS: &[(&str, &str)] = &[
    ("02-lexical.md", include_str!("../../../../specification/02-lexical.md")),
    ("03-syntax.md", include_str!("../../../../specification/03-syntax.md")),
    ("04-types.md", include_str!("../../../../specification/04-types.md")),
    ("05-memory.md", include_str!("../../../../specification/05-memory.md")),
    ("06-effects.md", include_str!("../../../../specification/06-effects.md")),
    ("07-errors.md", include_str!("../../../../specification/07-errors.md")),
    ("08-concurrency.md", include_str!("../../../../specification/08-concurrency.md")),
    ("09-modules.md", include_str!("../../../../specification/09-modules.md")),
    ("10-compile-time.md", include_str!("../../../../specification/10-compile-time.md")),
    ("11-unsafe.md", include_str!("../../../../specification/11-unsafe.md")),
    ("12-contracts.md", include_str!("../../../../specification/12-contracts.md")),
    ("13-representation.md", include_str!("../../../../specification/13-representation.md")),
    ("14-protocol.md", include_str!("../../../../specification/14-protocol.md")),
    ("LINTS.md", include_str!("../../../../docs/LINTS.md")),
];

pub struct Explanation {
    pub chapter: &'static str,
    /// The rule, in Markdown, as the specification states it.
    pub rule: String,
    /// Example programs in the chapters that break the rule.
    pub examples: Vec<&'static str>,
}

/// The explanation of a rule such as `SYN-20`, or `None` if the specification has no such rule.
pub fn explain(code: &str) -> Option<Explanation> {
    let start_of = |id: &str| format!("**{id}.**");
    let (chapter, text) = CHAPTERS.iter().find(|(_, t)| t.lines().any(|l| l.starts_with(&start_of(code))))?;
    let mut rule = Vec::new();
    let mut lines = text.lines().skip_while(|l| !l.starts_with(&start_of(code)));
    rule.extend(lines.next());
    // A rule runs to the next rule or heading, with its tables and lists.
    for l in lines {
        let next_rule = l.starts_with("**") && l.split(".**").next().is_some_and(|id| is_code(&id[2..]));
        if l.starts_with('#') || next_rule {
            break;
        }
        rule.push(l);
    }
    let rule = rule.join("\n").trim_end().to_string();
    let marker = format!("// rejects: {code}\n");
    let examples = CHAPTERS
        .iter()
        .flat_map(|(_, t)| t.split("```opoka\n").skip(1))
        .filter_map(|block| block.strip_prefix(&marker))
        .filter_map(|block| block.split("```").next())
        .collect();
    Some(Explanation { chapter, rule, examples })
}

/// Whether a string has the form of a rule ID: `SYN-20`.
pub fn is_code(s: &str) -> bool {
    s.split_once('-').is_some_and(|(prefix, n)| {
        !prefix.is_empty() && prefix.bytes().all(|b| b.is_ascii_uppercase()) && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
    })
}

/// Every rule of the specification, in the order of the chapters.
pub fn codes() -> Vec<&'static str> {
    let id = |l: &'static str| l.strip_prefix("**").and_then(|l| l.split(".**").next()).filter(|id| is_code(id));
    CHAPTERS.iter().flat_map(|(_, t)| t.lines().filter_map(id)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_rule_has_an_explanation() {
        let codes = codes();
        assert!(codes.len() > 300, "only {} rules found", codes.len());
        for code in codes {
            let e = explain(code).unwrap();
            assert!(e.rule.starts_with(&format!("**{code}.**")), "{code}");
            assert!(e.rule.len() > 40, "{code}: {}", e.rule);
        }
        assert!(explain("SYN-999").is_none());
        assert!(explain("nonsense").is_none());
    }

    #[test]
    fn an_explanation_ends_at_the_next_rule_and_brings_examples() {
        let e = explain("SYN-28").unwrap();
        assert_eq!(e.chapter, "03-syntax.md");
        assert!(!e.rule.contains("SYN-29"));
        let e = explain("MOD-13").unwrap();
        assert!(e.examples.iter().any(|x| x.contains("struct Secret")));
    }
}
