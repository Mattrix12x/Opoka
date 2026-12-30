use std::collections::BTreeMap;
use std::io::Read;

fn cents(t: &str) -> Option<i64> {
    let (a, b) = match t.split_once('.') {
        Some((a, b)) => {
            if b.len() != 2 {
                return None;
            }
            (a, b)
        }
        None => (t, "00"),
    };
    if a.is_empty() || !a.bytes().chain(b.bytes()).all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(a.parse::<i64>().ok()? * 100 + b.parse::<i64>().ok()?)
}

fn money(n: i64) -> String {
    format!("{}.{:02}", n / 100, n % 100)
}

fn main() {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).unwrap();
    let mut b: BTreeMap<&str, i64> = BTreeMap::new();
    for (i, line) in text.lines().enumerate() {
        if line.is_empty() {
            continue;
        }
        let (head, who) = line.split_once(':').unwrap();
        let (name, amount) = head.split_once(' ').unwrap();
        let Some(c) = cents(amount) else {
            println!("error in line {}: {}", i + 1, amount);
            return;
        };
        *b.entry(name).or_default() += c;
        let who: Vec<&str> = who.split_whitespace().collect();
        let n = who.len() as i64;
        for (k, w) in who.iter().enumerate() {
            *b.entry(w).or_default() -= c / n + if (k as i64) < c % n { 1 } else { 0 };
        }
    }
    for (n, v) in &b {
        let sign = if *v > 0 { "+" } else if *v < 0 { "-" } else { "" };
        println!("{n} {sign}{}", money(v.abs()));
    }
    loop {
        let (mut d, mut c) = ("", "");
        let (mut least, mut most) = (0, 0);
        for (n, v) in &b {
            if *v < least {
                least = *v;
                d = n;
            }
            if *v > most {
                most = *v;
                c = n;
            }
        }
        if most == 0 {
            break;
        }
        let x = most.min(-least);
        *b.get_mut(d).unwrap() += x;
        *b.get_mut(c).unwrap() -= x;
        println!("{d} pays {c} {}", money(x));
    }
}
