//! The part of Markdown that comments use: paragraphs, headings, lists, code, tables, emphasis and links.

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Turns a comment into HTML. `link` gives the address of what a piece of code names, and `code` shows a program.
pub fn html(text: &str, link: &dyn Fn(&str) -> Option<String>, code: &dyn Fn(&str) -> String) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = String::new();
    let mut i = 0;
    let bullet = |l: &str| {
        let t = l.trim_start();
        let number = t.split_once(". ").is_some_and(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        if t.starts_with("- ") || t.starts_with("* ") { Some((false, t[2..].to_string())) } else if number { Some((true, t.split_once(". ").unwrap().1.to_string())) } else { None }
    };
    while i < lines.len() {
        let l = lines[i];
        if l.trim().is_empty() {
            i += 1;
        } else if let Some(fence) = l.trim_start().strip_prefix("```") {
            let end = (i + 1..lines.len()).find(|j| lines[*j].trim_start().starts_with("```")).unwrap_or(lines.len());
            let body = lines[i + 1..end].join("\n");
            let opoka = fence.is_empty() || fence.starts_with("opoka");
            out += &format!("<pre><code>{}</code></pre>\n", if opoka { code(&body) } else { escape(&body) });
            i = end + 1;
        } else if l.starts_with("    ") {
            let end = (i..lines.len()).find(|j| !lines[*j].starts_with("    ") && !lines[*j].trim().is_empty()).unwrap_or(lines.len());
            let body: Vec<&str> = lines[i..end].iter().map(|l| l.get(4..).unwrap_or("")).collect();
            out += &format!("<pre><code>{}</code></pre>\n", code(body.join("\n").trim_end()));
            i = end;
        } else if l.starts_with('#') {
            let level = l.bytes().take_while(|b| *b == b'#').count().min(3) + 3;
            out += &format!("<h{level}>{}</h{level}>\n", inline(l.trim_start_matches('#').trim(), link));
            i += 1;
        } else if l.starts_with('|') {
            let end = (i..lines.len()).find(|j| !lines[*j].starts_with('|')).unwrap_or(lines.len());
            out += "<table>\n";
            for (k, row) in lines[i..end].iter().enumerate().filter(|(k, _)| *k != 1) {
                let cell = if k == 0 { "th" } else { "td" };
                let cells: String = row.trim_matches('|').split('|').map(|c| format!("<{cell}>{}</{cell}>", inline(c.trim(), link))).collect();
                out += &format!("<tr>{cells}</tr>\n");
            }
            out += "</table>\n";
            i = end;
        } else if let Some((numbered, _)) = bullet(l) {
            let tag = if numbered { "ol" } else { "ul" };
            out += &format!("<{tag}>\n");
            while let Some((_, first)) = lines.get(i).and_then(|l| bullet(l)) {
                let mut item = first;
                i += 1;
                while i < lines.len() && !lines[i].trim().is_empty() && bullet(lines[i]).is_none() {
                    item += "\n";
                    item += lines[i].trim_start();
                    i += 1;
                }
                out += &format!("<li>{}</li>\n", inline(&item, link));
            }
            out += &format!("</{tag}>\n");
        } else {
            let end = (i..lines.len()).find(|j| *j > i && (lines[*j].trim().is_empty() || lines[*j].trim_start().starts_with("```") || lines[*j].starts_with('|') || bullet(lines[*j]).is_some())).unwrap_or(lines.len());
            out += &format!("<p>{}</p>\n", inline(&lines[i..end].join("\n"), link));
            i = end;
        }
    }
    out
}

fn inline(text: &str, link: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find(['`', '*', '[']) {
        out += &escape(&rest[..i]);
        rest = &rest[i..];
        if let Some((code, after)) = rest.strip_prefix('`').and_then(|r| r.split_once('`')) {
            let shown = format!("<code>{}</code>", escape(code));
            out += &link(code).map_or(shown.clone(), |to| format!("<a href=\"{}\">{shown}</a>", escape(&to)));
            rest = after;
        } else if let Some((strong, after)) = rest.strip_prefix("**").and_then(|r| r.split_once("**")).filter(|x| !x.0.is_empty()) {
            out += &format!("<strong>{}</strong>", inline(strong, link));
            rest = after;
        } else if let Some((soft, after)) = rest.strip_prefix('*').and_then(|r| r.split_once('*')).filter(|x| !x.0.is_empty() && !x.0.starts_with(' ') && !x.0.ends_with(' ')) {
            out += &format!("<em>{}</em>", inline(soft, link));
            rest = after;
        } else if let Some((name, to, after)) = linked(rest).filter(|x| ["https://", "http://", "#"].iter().any(|s| x.1.starts_with(s)) || !x.1.contains(':')) {
            out += &format!("<a href=\"{}\">{}</a>", escape(to), inline(name, link));
            rest = after;
        } else {
            out += &escape(&rest[..1]);
            rest = &rest[1..];
        }
    }
    out + &escape(rest)
}

/// `[name](address)`, and what comes after it.
fn linked(s: &str) -> Option<(&str, &str, &str)> {
    let (name, rest) = s.strip_prefix('[')?.split_once("](")?;
    let (to, after) = rest.split_once(')')?;
    (!name.contains(['[', '\n']) && !to.contains([' ', '\n'])).then_some((name, to, after))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(text: &str) -> String {
        html(text, &|c| (c == "Vec").then(|| "alloc.vec.html#Vec".into()), &escape)
    }

    #[test]
    fn comments_become_pages() {
        assert_eq!(shown("One `Vec` and `a < b`,\n**two** *three*."), "<p>One <a href=\"alloc.vec.html#Vec\"><code>Vec</code></a> and <code>a &lt; b</code>,\n<strong>two</strong> <em>three</em>.</p>\n");
        assert_eq!(shown("So:\n\n    let a;\n\n    b();\n\nEnd"), "<p>So:</p>\n<pre><code>let a;\n\nb();</code></pre>\n<p>End</p>\n");
        assert_eq!(shown("Both:\n- a\n  more\n- b"), "<p>Both:</p>\n<ul>\n<li>a\nmore</li>\n<li>b</li>\n</ul>\n");
        assert_eq!(shown("| a | b |\n|---|---|\n| 1 | 2 |"), "<table>\n<tr><th>a</th><th>b</th></tr>\n<tr><td>1</td><td>2</td></tr>\n</table>\n");
        assert_eq!(shown("2 * 3 and [x] and a*"), "<p>2 * 3 and [x] and a*</p>\n");
    }

    #[test]
    fn nothing_gets_out_of_a_comment() {
        assert_eq!(shown("<script>alert(1)</script>"), "<p>&lt;script&gt;alert(1)&lt;/script&gt;</p>\n");
        assert!(!shown("[x](javascript:alert)").contains("href"));
        assert!(!shown("[x](https://a\"onclick=b)").contains("a\"on"));
    }
}
