//! Two threads look for primes below four million, and take the numbers in blocks from a common counter.

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::thread;

fn is_prime(n: u32) -> bool {
    let mut d = 3;
    while d * d <= n {
        if n % d == 0 {
            return false;
        }
        d += 2;
    }
    n % 2 == 1 && n > 1 || n == 2
}

fn work(next: &AtomicU32, found: &AtomicU32) {
    let mut mine = 0;
    loop {
        let from = next.fetch_add(1000, Relaxed);
        if from >= 4000000 {
            break;
        }
        for n in from..from + 1000 {
            if is_prime(n) {
                mine += 1;
            }
        }
    }
    found.fetch_add(mine, Relaxed);
}

fn main() {
    let (next, found) = (AtomicU32::new(0), AtomicU32::new(0));
    thread::scope(|s| {
        for _ in 0..2 {
            s.spawn(|| work(&next, &found));
        }
    });
    println!("{}", found.load(Relaxed));
}
