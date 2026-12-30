// Confirms programs/01-rust.rs is a valid program with the reference behaviour.
// Run via ../check-real.sh.
#[allow(dead_code)]
#[path = "../programs/01-rust.rs"]
mod geometry;
use geometry::*;

#[test]
fn reference_behaviour() {
    assert!(matches!(sum(&[1, 2, 3]), Ok(6)));
    assert!(matches!(sum(&[i64::MAX, 1]), Err(SumError::Overflow)));
    let rect = Shape::Rect { min: Point { x: 0, y: 0 }, max: Point { x: 2, y: 3 } };
    assert_eq!(area(&rect), 6);
    let circle = Shape::Circle { center: Point { x: 0, y: 0 }, radius: 2 };
    assert_eq!(area(&circle), 12);
    assert_eq!(max(5, 3), 5);
}
