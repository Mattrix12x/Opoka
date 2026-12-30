//! How long points of the plane stay near zero: floats in a loop whose end depends on them.

fn rounds(x: f64, y: f64, most: u32) -> u32 {
    let (mut a, mut b) = (0.0, 0.0);
    for i in 0..most {
        let (p, q) = (a * a, b * b);
        if p + q > 4.0 {
            return i;
        }
        b = 2.0 * a * b + y;
        a = p - q + x;
    }
    most
}

fn main() {
    let n = 1000u32;
    let mut sum = 0u64;
    for i in 0..n {
        for j in 0..n {
            sum += rounds(j as f64 * 3.0 / n as f64 - 2.0, i as f64 * 2.0 / n as f64 - 1.0, 500) as u64;
        }
    }
    println!("{sum}");
}
