//! Primes below twenty million: a large array of flags with a step that grows.

fn primes(limit: usize) -> usize {
    let mut composite = Vec::new();
    for _ in 0..limit {
        composite.push(false);
    }
    let mut count = 0;
    for i in 2..limit {
        if composite[i] {
            continue;
        }
        count += 1;
        let mut j = i * i;
        while j < limit {
            composite[j] = true;
            j += i;
        }
    }
    count
}

fn main() {
    println!("{}", primes(20000000));
}
