use std::collections::{HashMap, HashSet};
use std::io::Read;

type Lines = Vec<String>;
type Step = Box<dyn Fn(Lines, &mut HashMap<String, Lines>) -> Lines>;

fn number(w: &str) -> Option<usize> {
    if !w.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    w.parse().ok().filter(|n| (1..=999999).contains(n))
}

fn step(s: &str, saved: &mut HashSet<String>) -> Option<Step> {
    let w: Vec<&str> = s.split(' ').collect();
    if w[1..].iter().any(|x| x.is_empty()) {
        return None;
    }
    Some(match w[..] {
        ["upper"] => Box::new(|v, _| v.iter().map(|l| l.to_ascii_uppercase()).collect()),
        ["backwards"] => Box::new(|v, _| v.iter().map(|l| l.chars().rev().collect()).collect()),
        ["sort"] => Box::new(|mut v, _| {
            v.sort();
            v
        }),
        ["sort", n] => {
            let n = number(n)?;
            Box::new(move |mut v, _| {
                v.sort_by_key(|l| l.split(' ').filter(|x| !x.is_empty()).nth(n - 1).map(String::from));
                v
            })
        }
        ["unique"] => Box::new(|mut v, _| {
            let mut seen = HashSet::new();
            v.retain(|l| seen.insert(l.clone()));
            v
        }),
        [how @ ("with" | "without"), x] => {
            let (x, with) = (x.to_string(), how == "with");
            Box::new(move |mut v, _| {
                v.retain(|l| l.contains(&x) == with);
                v
            })
        }
        ["replace", a, b] => {
            let (a, b) = (a.to_string(), b.to_string());
            Box::new(move |v, _| v.iter().map(|l| l.replace(&a, &b)).collect())
        }
        ["first", n] => {
            let n = number(n)?;
            Box::new(move |mut v, _| {
                v.truncate(n);
                v
            })
        }
        ["last", n] => {
            let n = number(n)?;
            Box::new(move |mut v, _| v.split_off(v.len().saturating_sub(n)))
        }
        ["number"] => Box::new(|v, _| v.iter().enumerate().map(|(i, l)| format!("{}: {l}", i + 1)).collect()),
        ["count"] => Box::new(|v, _| vec![v.len().to_string()]),
        ["save", n] => {
            let n = n.to_string();
            saved.insert(n.clone());
            Box::new(move |v, kept| {
                kept.insert(n.clone(), v.clone());
                v
            })
        }
        ["add", n] if saved.contains(n) => {
            let n = n.to_string();
            Box::new(move |mut v, kept| {
                v.extend(kept[&n].iter().cloned());
                v
            })
        }
        _ => return None,
    })
}

fn main() {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).unwrap();
    let (first, rest) = text.split_once('\n').unwrap_or((&text, ""));
    let mut saved = HashSet::new();
    let mut steps = vec![];
    for (i, s) in first.split(" | ").enumerate() {
        match step(s, &mut saved) {
            Some(s) => steps.push(s),
            None => {
                println!("error: step {}", i + 1);
                return;
            }
        }
    }
    let mut v: Lines = rest.lines().map(String::from).collect();
    let mut kept = HashMap::new();
    for s in steps {
        v = s(v, &mut kept);
    }
    for l in v {
        println!("{l}");
    }
}
