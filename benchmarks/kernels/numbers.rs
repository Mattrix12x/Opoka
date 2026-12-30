//! Whole numbers: the longest chain of Collatz below two million, and greatest common divisors.

fn chain(n: u64) -> u32 {
    let (mut x, mut steps) = (n, 1);
    while x != 1 {
        x = if x % 2 == 0 { x / 2 } else { 3 * x + 1 };
        steps += 1;
    }
    steps
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

fn main() {
    let (mut best, mut longest) = (0, 0);
    for n in 1..2000000 {
        let c = chain(n);
        if c > longest {
            (best, longest) = (n, c);
        }
    }
    let mut sum = 0;
    for a in 1..3000 {
        for b in 1..1000 {
            sum += gcd(a, b);
        }
    }
    println!("{best} {longest} {sum}");
}
