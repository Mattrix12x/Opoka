//! Methods of trait objects, called through their tables.

trait Shape {
    fn area(&self) -> f64;
}

struct Square {
    side: f64,
}

struct Rectangle {
    width: f64,
    height: f64,
}

struct Triangle {
    base: f64,
    height: f64,
}

impl Shape for Square {
    fn area(&self) -> f64 {
        self.side * self.side
    }
}

impl Shape for Rectangle {
    fn area(&self) -> f64 {
        self.width * self.height
    }
}

impl Shape for Triangle {
    fn area(&self) -> f64 {
        0.5 * self.base * self.height
    }
}

fn main() {
    let mut all: Vec<Box<dyn Shape>> = Vec::new();
    let mut x = 1u32;
    for _ in 0..1000 {
        x = x.wrapping_mul(1103515245).wrapping_add(12345);
        let (a, b) = ((x >> 16 & 15) as f64, (x >> 20 & 15) as f64);
        all.push(match x >> 28 & 3 {
            0 => Box::new(Square { side: a }),
            1 => Box::new(Rectangle { width: a, height: b }),
            _ => Box::new(Triangle { base: a, height: b }),
        });
    }
    let mut sum = 0.0;
    for _ in 0..200000 {
        for s in &all {
            sum += s.area();
        }
    }
    println!("{sum:.1}");
}
