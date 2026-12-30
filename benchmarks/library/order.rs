//! Sorts a million records by two of their fields, and three million numbers, with the library.

#[derive(Copy, Clone)]
struct Record {
    id: u32,
    score: u32,
    #[allow(dead_code)]
    weight: f64,
}

fn main() {
    let mut x = 2463534242u32;
    let mut records = Vec::new();
    let mut numbers = Vec::new();
    for i in 0..3000000 {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        numbers.push(x as u64 * 0x1_0000_0001);
        if i % 3 == 0 {
            records.push(Record { id: i, score: x % 1000, weight: i as f64 });
        }
    }
    records.sort_by(|a, b| b.score.cmp(&a.score).then(a.id.cmp(&b.id)));
    numbers.sort();
    let mut sum = 0u64;
    for i in 0..1000 {
        let r = records[i * 1000];
        sum = sum.wrapping_mul(31).wrapping_add((r.id ^ r.score) as u64).wrapping_add(numbers[i * 3000]);
    }
    println!("{sum}");
}
