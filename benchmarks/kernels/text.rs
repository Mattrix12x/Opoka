//! Writes six million numbers as text and reads them back.

use std::fmt::Write;

fn main() {
    let mut s = String::new();
    let (mut length, mut sum) = (0, 0);
    for i in 0..6000000u32 {
        s.clear();
        write!(s, "{}", i.wrapping_mul(2654435761)).unwrap();
        length += s.len();
        let mut n = 0u64;
        for b in s.bytes() {
            n = n * 10 + (b - b'0') as u64;
        }
        sum += n;
    }
    println!("{length} {sum}");
}
