//! A hash table with open addressing: three million keys, looked up and counted.

#[derive(Copy, Clone)]
struct Entry {
    key: u64,
    count: u64,
}

struct Table {
    entries: Vec<Entry>,
    mask: usize,
}

impl Table {
    fn new(bits: u32) -> Table {
        Table { entries: vec![Entry { key: 0, count: 0 }; 1 << bits], mask: (1 << bits) - 1 }
    }

    fn add(&mut self, key: u64) {
        let mut i = (key.wrapping_mul(0x9e3779b97f4a7c15) >> 40) as usize & self.mask;
        loop {
            let e = &mut self.entries[i];
            if e.count == 0 || e.key == key {
                e.key = key;
                e.count += 1;
                return;
            }
            i = (i + 1) & self.mask;
        }
    }
}

fn main() {
    let mut t = Table::new(20);
    let mut x = 88172645463325252u64;
    for _ in 0..20000000 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        t.add(x % 500000);
    }
    let (mut used, mut most) = (0, 0);
    for e in &t.entries {
        if e.count > 0 {
            used += 1;
            most = most.max(e.count);
        }
    }
    println!("{used} {most}");
}
