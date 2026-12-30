use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

#[derive(Default)]
struct Page<'a> {
    visits: u64,
    users: BTreeSet<&'a str>,
    total: u64,
    slowest: u64,
}

fn number(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<u32>().ok().map(u64::from)
}

fn main() {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).unwrap();
    let mut pages: BTreeMap<&str, Page> = BTreeMap::new();
    let mut users: BTreeMap<&str, Vec<u64>> = BTreeMap::new();
    let mut bad = 0;
    for line in text.lines().filter(|l| !l.is_empty()) {
        let parts: Vec<&str> = line.split(' ').collect();
        let [time, user, page, ms] = parts[..] else {
            bad += 1;
            continue;
        };
        let (Some(time), Some(ms), false, false) = (number(time), number(ms), user.is_empty(), page.is_empty()) else {
            bad += 1;
            continue;
        };
        let p = pages.entry(page).or_default();
        p.visits += 1;
        p.users.insert(user);
        p.total += ms;
        p.slowest = p.slowest.max(ms);
        users.entry(user).or_default().push(time);
    }
    let mut sorted: Vec<_> = pages.iter().collect();
    sorted.sort_by_key(|(_, p)| std::cmp::Reverse(p.visits));
    for (name, p) in sorted {
        println!("{name} visits={} users={} average={} slowest={}", p.visits, p.users.len(), p.total / p.visits, p.slowest);
    }
    for (name, times) in &mut users {
        times.sort();
        println!("{name} sessions={}", 1 + times.windows(2).filter(|w| w[1] - w[0] > 1800).count());
    }
    println!("bad={bad}");
}
