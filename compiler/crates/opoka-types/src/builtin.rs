//! What numbers, characters and arrays have without a declaration: the methods of TYP-7, the
//! conversions of TYP-43 and the constants of the numeric types.

use crate::cx::Cx;
use crate::hir::{BinOp, ExprKind, Op};
use crate::ty::{Arg, Int, Ty, TyKind};

pub struct Method {
    pub op: Op,
    /// After the receiver.
    pub params: Vec<Ty>,
    pub ret: Ty,
    pub traps: bool,
}

const OPERATIONS: [(&str, BinOp); 7] = [
    ("add", BinOp::Add), ("sub", BinOp::Sub), ("mul", BinOp::Mul), ("div", BinOp::Div), ("rem", BinOp::Rem), ("shl", BinOp::Shl), ("shr", BinOp::Shr),
];

fn option(cx: &Cx, t: Ty) -> Ty {
    cx.lang("Option").map_or(cx.types.error(), |d| cx.types.mk(TyKind::Adt(d, vec![Arg::Ty(t)])))
}

/// A method of a number.
pub fn method(cx: &Cx, t: Ty, name: &str) -> Option<Method> {
    let ty = &cx.types;
    let one = |op, params: Vec<Ty>, ret, traps| Some(Method { op, params, ret, traps });
    let u32_ = ty.int(Int::U(32));
    match &*ty.kind(t) {
        TyKind::Int(i) => {
            if let Some((how, what)) = name.split_once('_') {
                let bin = OPERATIONS.iter().find(|x| x.0 == what).map(|x| x.1);
                let divides = matches!(bin, Some(BinOp::Div | BinOp::Rem));
                let shifts = matches!(bin, Some(BinOp::Shl | BinOp::Shr));
                let pair = ty.mk(TyKind::Tuple(vec![t, ty.bool()]));
                match (how, bin) {
                    ("wrapping", Some(b)) => return one(Op::Wrapping(b), vec![t], t, divides),
                    ("checked", Some(b)) => return one(Op::Checked(b), vec![t], option(cx, t), false),
                    ("saturating", Some(b)) if !divides && !shifts => return one(Op::Saturating(b), vec![t], t, false),
                    ("overflowing", Some(b)) => return one(Op::Overflowing(b), vec![t], pair, divides),
                    ("wrapping", None) if what == "neg" => return one(Op::WrappingNeg, vec![], t, false),
                    ("checked", None) if what == "neg" => return one(Op::CheckedNeg, vec![], option(cx, t), false),
                    ("overflowing", None) if what == "neg" => return one(Op::OverflowingNeg, vec![], pair, false),
                    ("checked", None) if what == "pow" => return one(Op::CheckedPow, vec![u32_], option(cx, t), false),
                    ("wrapping", None) if what == "pow" => return one(Op::WrappingPow, vec![u32_], t, false),
                    _ => {}
                }
            }
            match name {
                "abs" if i.signed() => one(Op::Abs, vec![], t, true),
                "unsigned_abs" if i.signed() => one(Op::UnsignedAbs, vec![], ty.int(i.unsigned()), false),
                "count_ones" => one(Op::CountOnes, vec![], u32_, false),
                "leading_zeros" => one(Op::LeadingZeros, vec![], u32_, false),
                "trailing_zeros" => one(Op::TrailingZeros, vec![], u32_, false),
                "rotate_left" => one(Op::RotateLeft, vec![u32_], t, false),
                "rotate_right" => one(Op::RotateRight, vec![u32_], t, false),
                "min" => one(Op::Min, vec![t], t, false),
                "max" => one(Op::Max, vec![t], t, false),
                "pow" => one(Op::Pow, vec![u32_], t, true),
                "div_floor" => one(Op::DivFloor, vec![t], t, true),
                "rem_floor" => one(Op::RemFloor, vec![t], t, true),
                _ => None,
            }
        }
        TyKind::Float(n) => match name {
            "abs" => one(Op::Abs, vec![], t, false),
            "sqrt" => one(Op::Sqrt, vec![], t, false),
            "floor" => one(Op::Floor, vec![], t, false),
            "ceil" => one(Op::Ceil, vec![], t, false),
            "round" => one(Op::Round, vec![], t, false),
            "trunc" => one(Op::Trunc, vec![], t, false),
            "is_nan" => one(Op::IsNan, vec![], ty.bool(), false),
            "is_infinite" => one(Op::IsInfinite, vec![], ty.bool(), false),
            "to_bits" => one(Op::ToBits, vec![], ty.int(Int::U(*n)), false),
            "min" => one(Op::Min, vec![t], t, false),
            "max" => one(Op::Max, vec![t], t, false),
            _ => None,
        },
        TyKind::Array(e, _) => match name {
            "span" => one(Op::ArraySpan, vec![], ty.mk(TyKind::Span(*e)), false),
            "span_mut" => one(Op::ArraySpanMut, vec![], ty.mk(TyKind::SpanMut(*e)), false),
            "len" => one(Op::ArrayLen, vec![], ty.usize(), false),
            _ => None,
        },
        _ => None,
    }
}

/// The methods and constants that the compiler provides for a type, each with how it is written.
pub fn methods_of(cx: &Cx, t: Ty) -> Vec<(String, String)> {
    let mut names: Vec<String> = ["wrapping", "checked", "saturating", "overflowing"].iter().flat_map(|how| OPERATIONS.iter().map(|o| o.0).chain(["neg", "pow"]).map(move |what| format!("{how}_{what}"))).collect();
    let single = [
        "abs", "unsigned_abs", "count_ones", "leading_zeros", "trailing_zeros", "rotate_left", "rotate_right", "min", "max", "pow", "div_floor", "rem_floor", "sqrt", "floor", "ceil", "round", "trunc",
        "is_nan", "is_infinite", "to_bits", "span", "span_mut", "len",
    ];
    names.extend(single.map(String::from));
    names.into_iter().filter_map(|n| {
        let m = method(cx, t, &n)?;
        let params: Vec<String> = m.params.iter().map(|p| cx.show(*p)).collect();
        let shown = format!("fn {n}({}) -> {}", std::iter::once("self".to_string()).chain(params).collect::<Vec<_>>().join(", "), cx.show(m.ret));
        Some((n, shown))
    }).collect()
}

/// A constant of a numeric type.
pub fn constant(cx: &Cx, t: Ty, name: &str) -> Option<(ExprKind, Ty)> {
    let u32_ = cx.types.int(Int::U(32));
    Some(match (&*cx.types.kind(t), name) {
        (TyKind::Int(i), "MIN") => (ExprKind::Int(i.min() as u128), t),
        (TyKind::Int(i), "MAX") => (ExprKind::Int(i.max()), t),
        (TyKind::Int(i), "BITS") => (ExprKind::Int(i.bits() as u128), u32_),
        (TyKind::Char, "MAX") => (ExprKind::Int(char::MAX as u128), t),
        (TyKind::Float(32), "MAX") => (ExprKind::Float(f32::MAX as f64), t),
        (TyKind::Float(32), "MIN") => (ExprKind::Float(f32::MIN as f64), t),
        (TyKind::Float(32), "EPSILON") => (ExprKind::Float(f32::EPSILON as f64), t),
        (TyKind::Float(_), "MAX") => (ExprKind::Float(f64::MAX), t),
        (TyKind::Float(_), "MIN") => (ExprKind::Float(f64::MIN), t),
        (TyKind::Float(_), "EPSILON") => (ExprKind::Float(f64::EPSILON), t),
        (TyKind::Float(_), "INFINITY") => (ExprKind::Float(f64::INFINITY), t),
        (TyKind::Float(_), "NAN") => (ExprKind::Float(f64::NAN), t),
        _ => return None,
    })
}

pub const CONVERSIONS: [&str; 7] = ["from", "try_from", "truncate", "saturate", "try_truncate", "round_from", "from_bits"];

/// The bits that a float's significand holds, which are the integers it represents exactly.
fn significand(bits: u8) -> u32 {
    if bits == 32 { 24 } else { 53 }
}

/// Whether every value of `from` is a value of `to` (TYP-44).
pub fn exact(from: &TyKind, to: &TyKind) -> bool {
    use TyKind as T;
    match (from, to) {
        (T::Int(a), T::Int(b)) => {
            // `usize` has 32 or 64 bits, so it holds what 32 bits hold and 64 bits hold it.
            let least = |i: &Int| if matches!(i, Int::Isize | Int::Usize) { 32 } else { i.bits() };
            let same = matches!((a, b), (Int::Usize, Int::Usize) | (Int::Isize, Int::Isize));
            same || match (a.signed(), b.signed()) {
                (false, true) => a.bits() < least(b),
                (true, false) => false,
                _ => a.bits() <= least(b),
            }
        }
        (T::Int(Int::U(8)), T::Char) | (T::Char, T::Int(Int::U(32))) | (T::Bool, T::Int(_)) => true,
        (T::Int(i), T::Float(n)) => i.bits() - i.signed() as u32 <= significand(*n),
        (T::Float(a), T::Float(b)) => a <= b,
        _ => false,
    }
}

/// A conversion function of the type `to`, applied to a value of type `from` (TYP-43).
pub fn conversion(cx: &Cx, name: &str, from: Ty, to: Ty) -> Option<Method> {
    use TyKind as T;
    let (a, b) = (cx.types.kind(from), cx.types.kind(to));
    let one = |op, ret| Some(Method { op, params: vec![from], ret, traps: false });
    match (name, &*a, &*b) {
        ("from", a, b) if exact(a, b) => one(Op::From, to),
        ("try_from", T::Int(_) | T::Char, T::Int(_) | T::Char) => one(Op::TryFrom, option(cx, to)),
        ("truncate", T::Int(_), T::Int(_)) => one(Op::Truncate, to),
        ("saturate", T::Int(_) | T::Float(_), T::Int(_)) => one(Op::Saturate, to),
        ("try_truncate", T::Float(_), T::Int(_)) => one(Op::TryTruncate, option(cx, to)),
        ("round_from", T::Int(_) | T::Float(_), T::Float(_)) => one(Op::RoundFrom, to),
        ("from_bits", T::Int(Int::U(a)), T::Float(b)) if a == b => one(Op::FromBits, to),
        _ => None,
    }
}

/// The call that converts a number, for hints.
pub fn conversion_hint(cx: &Cx, from: Ty, to: Ty, value: &str) -> Option<String> {
    use TyKind as T;
    let (a, b) = (cx.types.kind(from), cx.types.kind(to));
    let t = cx.show(to);
    match (&*a, &*b) {
        (a, b) if exact(a, b) => Some(format!("convert it with `{t}.from({value})`")),
        (T::Int(_), T::Int(_)) => Some(format!(
            "not every `{}` is a `{t}`: `{t}.try_from({value})` gives an `Option[{t}]`, `{t}.truncate({value})` keeps the low bits, and `{t}.saturate({value})` clamps",
            cx.show(from)
        )),
        (T::Int(_) | T::Float(_), T::Float(_)) => Some(format!("`{t}.round_from({value})` gives the nearest `{t}`")),
        (T::Float(_), T::Int(_)) => Some(format!("`{t}.try_truncate({value})` gives an `Option[{t}]`, and `{t}.saturate({value})` clamps")),
        (T::Char, T::Int(_)) => Some(format!("`u32.from({value})` gives the code point of a character")),
        (T::Int(_), T::Char) => Some(format!("`char.try_from({value})` gives an `Option[char]`")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_conversions_are_those_of_the_specification() {
        let int = |s: &str| TyKind::Int(Int::parse(s).unwrap());
        for (a, b) in [("u8", "u32"), ("u32", "usize"), ("usize", "u64"), ("u7", "i8"), ("i16", "i16"), ("usize", "i128")] {
            assert!(exact(&int(a), &int(b)), "{a} to {b}");
        }
        for (a, b) in [("u64", "usize"), ("i8", "u128"), ("u8", "i8"), ("usize", "u32"), ("usize", "i64"), ("isize", "usize")] {
            assert!(!exact(&int(a), &int(b)), "{a} to {b}");
        }
        assert!(exact(&int("i32"), &TyKind::Float(64)) && exact(&int("u8"), &TyKind::Float(32)));
        assert!(!exact(&int("u32"), &TyKind::Float(32)) && !exact(&TyKind::Float(64), &TyKind::Float(32)));
    }
}
