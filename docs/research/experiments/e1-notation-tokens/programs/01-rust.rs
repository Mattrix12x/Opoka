pub struct Point {
    pub x: i32,
    pub y: i32,
}

pub enum Shape {
    Circle { center: Point, radius: u32 },
    Rect { min: Point, max: Point },
}

pub enum SumError {
    Overflow,
}

pub fn sum(values: &[i64]) -> Result<i64, SumError> {
    let mut total: i64 = 0;
    for v in values {
        total = total.checked_add(*v).ok_or(SumError::Overflow)?;
    }
    Ok(total)
}

pub fn area(shape: &Shape) -> u64 {
    match shape {
        Shape::Circle { radius, .. } => {
            let r = *radius as u64;
            3 * r * r
        }
        Shape::Rect { min, max } => {
            let w = (max.x - min.x).unsigned_abs() as u64;
            let h = (max.y - min.y).unsigned_abs() as u64;
            w * h
        }
    }
}

pub fn max<T: PartialOrd>(a: T, b: T) -> T {
    if a >= b { a } else { b }
}
