//! Trees that are built, counted and destroyed: many small allocations.

struct Tree {
    left: Option<Box<Tree>>,
    right: Option<Box<Tree>>,
}

fn build(depth: u32) -> Tree {
    if depth == 0 {
        return Tree { left: None, right: None };
    }
    Tree { left: Some(Box::new(build(depth - 1))), right: Some(Box::new(build(depth - 1))) }
}

fn count(t: &Tree) -> u32 {
    let mut n = 1;
    if let Some(b) = &t.left {
        n += count(b);
    }
    if let Some(b) = &t.right {
        n += count(b);
    }
    n
}

fn main() {
    let mut sum = 0;
    for i in 0..40 {
        let t = build(12 + i % 6);
        sum += count(&t);
    }
    println!("{sum}");
}
