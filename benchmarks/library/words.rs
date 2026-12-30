//! Counts the words of a text of 20 MB with the library's hash map, and sorts them by how often they occur.

use std::collections::HashMap;
use std::fmt::Write;

fn main() {
    let mut text = String::new();
    let mut x = 2463534242u32;
    for _ in 0..3000000 {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        write!(text, "w{} ", x % 1000 * (x >> 16) % 100000).unwrap();
    }
    let mut counts: HashMap<&str, u32> = HashMap::new();
    for word in text.split(' ') {
        *counts.entry(word).or_insert(0) += 1;
    }
    let mut all: Vec<(&str, u32)> = counts.into_iter().collect();
    all.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    for (word, n) in &all[..5] {
        println!("{word} {n}");
    }
    println!("{}", all.len());
}
