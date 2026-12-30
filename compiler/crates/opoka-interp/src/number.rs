//! Arithmetic on integers of every width. Values are 128 bits wide and extended as their type does.

use opoka_mir::mir::BinOp;
use opoka_types::ty::Int;

/// The result modulo 2^N, and whether the exact one is another. The divisor is not zero, and a shift
/// amount is less than the width.
pub fn calculate(op: BinOp, a: u128, b: u128, i: Int) -> (u128, bool) {
    let signed = i.signed();
    let (x, y) = (a as i128, b as i128);
    let (exact, beyond) = match (op, signed) {
        (BinOp::Add, true) => { let (v, o) = x.overflowing_add(y); (v as u128, o) }
        (BinOp::Sub, true) => { let (v, o) = x.overflowing_sub(y); (v as u128, o) }
        (BinOp::Mul, true) => { let (v, o) = x.overflowing_mul(y); (v as u128, o) }
        (BinOp::Div, true) => { let (v, o) = x.overflowing_div(y); (v as u128, o) }
        (BinOp::Rem, true) => { let (v, o) = x.overflowing_rem(y); return (v as u128, o || y == -1 && x == i.min()) }
        (BinOp::Add, false) => a.overflowing_add(b),
        (BinOp::Sub, false) => a.overflowing_sub(b),
        (BinOp::Mul, false) => a.overflowing_mul(b),
        (BinOp::Div, false) => (a / b, false),
        (BinOp::Rem, false) => (a % b, false),
        (BinOp::And, _) => (a & b, false),
        (BinOp::Or, _) => (a | b, false),
        (BinOp::Xor, _) => (a ^ b, false),
        (BinOp::Shl, _) => return (i.wrap(a << (b as u32 & 127)), false),
        (BinOp::Shr, true) => ((x >> (b as u32 & 127)) as u128, false),
        (BinOp::Shr, false) => (a >> (b as u32 & 127), false),
        _ => unreachable!("a comparison has another function"),
    };
    let v = i.wrap(exact);
    (v, beyond || v != exact)
}

pub fn compare(op: BinOp, a: u128, b: u128, signed: bool) -> bool {
    let order = if signed { (a as i128).cmp(&(b as i128)) } else { a.cmp(&b) };
    holds(op, Some(order))
}

pub fn holds(op: BinOp, order: Option<std::cmp::Ordering>) -> bool {
    use std::cmp::Ordering::*;
    match op {
        BinOp::Eq => order == Some(Equal),
        BinOp::Ne => order != Some(Equal),
        BinOp::Lt => order == Some(Less),
        BinOp::Le => matches!(order, Some(Less | Equal)),
        BinOp::Gt => order == Some(Greater),
        _ => matches!(order, Some(Greater | Equal)),
    }
}

/// The part of a float before the point, clamped to the type; NaN is 0.
pub fn clamp(v: f64, i: Int) -> u128 {
    if v.is_nan() {
        return 0;
    }
    let v = v.trunc();
    if i.signed() {
        if v <= i.min() as f64 { i.min() as u128 } else if v >= i.max() as f64 { i.max() } else { v as i128 as u128 }
    } else if v <= 0.0 {
        0
    } else if v >= i.max() as f64 {
        i.max()
    } else {
        v as u128
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_width_wraps_and_overflows_where_it_should() {
        let i = Int::I(8);
        let v = |x: i128| x as u128;
        assert_eq!(calculate(BinOp::Add, v(127), v(1), i), (v(-128), true));
        assert_eq!(calculate(BinOp::Div, v(-128), v(-1), i), (v(-128), true));
        assert_eq!(calculate(BinOp::Rem, v(-7), v(2), i), (v(-1), false));
        assert_eq!(calculate(BinOp::Shl, v(-1), v(7), i), (v(-128), false));
        assert_eq!(calculate(BinOp::Mul, 9, 60, Int::U(9)), (540 - 512, true));
        assert_eq!(calculate(BinOp::Sub, 0, 1, Int::U(128)), (u128::MAX, true));
        assert_eq!(calculate(BinOp::Mul, v(i128::MIN), v(-1), Int::I(128)), (v(i128::MIN), true));
        assert!(compare(BinOp::Lt, v(-1), 0, true) && !compare(BinOp::Lt, v(-1), 0, false));
    }

    #[test]
    fn floats_clamp() {
        assert_eq!(clamp(300.7, Int::U(8)), 255);
        assert_eq!(clamp(-1e30, Int::I(16)) as i128, -32768);
        assert_eq!((clamp(f64::NAN, Int::I(8)), clamp(-0.9, Int::U(8)), clamp(41.9, Int::I(64))), (0, 0, 41));
        assert_eq!((clamp(9.3e18, Int::I(64)), clamp(1e40, Int::U(128))), (i64::MAX as u128, u128::MAX));
    }
}
