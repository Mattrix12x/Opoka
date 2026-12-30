//! The product of two matrices of 500 x 500 numbers.

fn product(a: &[f64], b: &[f64], n: usize) -> Vec<f64> {
    let mut c = vec![0.0; n * n];
    for i in 0..n {
        for k in 0..n {
            let x = a[i * n + k];
            for j in 0..n {
                c[i * n + j] += x * b[k * n + j];
            }
        }
    }
    c
}

fn main() {
    let n = 500;
    let a: Vec<f64> = (0..n * n).map(|i| (i % 7) as f64).collect();
    let b: Vec<f64> = (0..n * n).map(|i| (i % 5) as f64).collect();
    let mut sum = 0.0;
    for _ in 0..4 {
        for x in product(&a, &b, n) {
            sum += x;
        }
    }
    println!("{sum:.1}");
}
