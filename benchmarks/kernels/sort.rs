//! Quicksort of four million numbers, by hand: exchanges, and two indices that meet.

fn sort(v: &mut [u32]) {
    let n = v.len();
    if n < 2 {
        return;
    }
    let pivot = v[n / 2];
    let (mut i, mut j) = (0, n - 1);
    loop {
        while v[i] < pivot {
            i += 1;
        }
        while v[j] > pivot {
            j -= 1;
        }
        if i >= j {
            break;
        }
        v.swap(i, j);
        i += 1;
        j -= 1;
    }
    let (left, right) = v.split_at_mut(i);
    sort(left);
    sort(right);
}

fn main() {
    let mut v = Vec::new();
    let mut x = 2463534242u32;
    for _ in 0..4000000 {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        v.push(x);
    }
    sort(&mut v);
    let mut sum = 0u64;
    for i in (0..v.len()).step_by(1000) {
        assert!(i == 0 || v[i - 1] <= v[i]);
        sum = sum.wrapping_mul(31).wrapping_add(v[i] as u64);
    }
    println!("{sum}");
}
