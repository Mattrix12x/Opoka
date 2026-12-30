//! What operations give for numbers that are known: the definition of LIR's arithmetic as a program.
//! The optimiser calculates constants with it and [`crate::run`] runs programs with it. The tests of
//! the backends compare machine code with it.
//!
//! A number is its bits, without a sign and with zeros above its width. A vector is the bits of its
//! lanes, the first one lowest; vectors have at most 16 bytes here.

use crate::*;

pub type Bits = u128;

/// The bits that a type has.
pub fn mask(ty: Type) -> Bits {
    let n = ty.bits();
    if n >= 128 { Bits::MAX } else { (1 << n) - 1 }
}
/// A number of a type with its sign.
pub fn signed(ty: Type, v: Bits) -> i128 {
    let above = 128 - ty.bits();
    ((v << above) as i128) >> above
}
/// The smallest and the largest number with a sign.
pub fn least(ty: Type) -> i128 {
    i128::MIN >> (128 - ty.bits())
}
pub fn most(ty: Type) -> i128 {
    i128::MAX >> (128 - ty.bits())
}

/// Applies a function to each lane of up to two values.
fn lanes(from: Type, to: Type, a: Bits, b: Bits, f: impl Fn(Type, Bits, Bits) -> Option<Bits>) -> Option<Bits> {
    let (Type::Vector(l, n), Type::Vector(r, _)) = (from, to) else { return Some(f(from, a, b)? & mask(to)) };
    if from.size() > 16 || to.size() > 16 {
        return None;
    }
    let (l, r) = (l.of(), r.of());
    let mut out = 0;
    for i in 0..n as u32 {
        let lane = |v: Bits| v >> (i * l.bits()) & mask(l);
        out |= (f(l, lane(a), lane(b))? & mask(r)) << (i * r.bits());
    }
    Some(out)
}

/// A float operation in the precision of its type.
fn float(ty: Type, a: Bits, b: Bits, single: impl Fn(f32, f32) -> f32, double: impl Fn(f64, f64) -> f64) -> Bits {
    if ty == Type::F32 { single(f32::from_bits(a as u32), f32::from_bits(b as u32)).to_bits() as Bits } else { double(f64::from_bits(a as u64), f64::from_bits(b as u64)).to_bits() as Bits }
}
/// A float as the wider type, which changes nothing about it.
fn wide(ty: Type, v: Bits) -> f64 {
    if ty == Type::F32 { f32::from_bits(v as u32) as f64 } else { f64::from_bits(v as u64) }
}

pub fn unary(op: Unary, ty: Type, a: Bits) -> Option<Bits> {
    lanes(ty, ty, a, 0, |t, a, _| {
        let n = t.bits();
        let one = |single: fn(f32) -> f32, double: fn(f64) -> f64| float(t, a, 0, |a, _| single(a), |a, _| double(a));
        Some(match op {
            Unary::Neg => a.wrapping_neg(),
            Unary::Not => !a,
            Unary::CountOnes => a.count_ones() as Bits,
            Unary::LeadingZeros => (a.leading_zeros() - (128 - n)) as Bits,
            Unary::TrailingZeros => a.trailing_zeros().min(n) as Bits,
            Unary::SwapBytes => a.swap_bytes() >> (128 - n),
            Unary::ReverseBits => a.reverse_bits() >> (128 - n),
            // The sign is a bit, also of a NaN.
            Unary::FloatNeg => a ^ 1 << (n - 1),
            Unary::FloatAbs => a & !(1 << (n - 1)),
            Unary::Sqrt => one(f32::sqrt, f64::sqrt),
            Unary::Floor => one(f32::floor, f64::floor),
            Unary::Ceil => one(f32::ceil, f64::ceil),
            Unary::Truncate => one(f32::trunc, f64::trunc),
            Unary::Nearest => one(f32::round_ties_even, f64::round_ties_even),
        })
    })
}

/// Nothing if the program would be undefined.
pub fn binary(op: Binary, ty: Type, a: Bits, b: Bits) -> Option<Bits> {
    lanes(ty, ty, a, b, |t, a, b| {
        let (x, y) = (signed(t, a), signed(t, b));
        let by = b as u32 % t.bits();
        if matches!(op, Binary::DivSigned | Binary::DivUnsigned | Binary::RemSigned | Binary::RemUnsigned) && b == 0 {
            return None;
        }
        if matches!(op, Binary::DivSigned | Binary::RemSigned) && x == least(t) && y == -1 {
            return None;
        }
        Some(match op {
            Binary::Add => a.wrapping_add(b),
            Binary::Sub => a.wrapping_sub(b),
            Binary::Mul => a.wrapping_mul(b),
            Binary::DivSigned => (x / y) as Bits,
            Binary::DivUnsigned => a / b,
            Binary::RemSigned => (x % y) as Bits,
            Binary::RemUnsigned => a % b,
            Binary::And => a & b,
            Binary::Or => a | b,
            Binary::Xor => a ^ b,
            Binary::Shl => a << by,
            Binary::ShrSigned => (x >> by) as Bits,
            Binary::ShrUnsigned => a >> by,
            Binary::MinSigned => x.min(y) as Bits,
            Binary::MinUnsigned => a.min(b),
            Binary::MaxSigned => x.max(y) as Bits,
            Binary::MaxUnsigned => a.max(b),
            Binary::FloatAdd => float(t, a, b, |a, b| a + b, |a, b| a + b),
            Binary::FloatSub => float(t, a, b, |a, b| a - b, |a, b| a - b),
            Binary::FloatMul => float(t, a, b, |a, b| a * b, |a, b| a * b),
            Binary::FloatDiv => float(t, a, b, |a, b| a / b, |a, b| a / b),
            Binary::FloatRem => float(t, a, b, |a, b| a % b, |a, b| a % b),
            Binary::CopySign => {
                let sign = 1 << (t.bits() - 1);
                a & !sign | b & sign
            }
        })
    })
}

/// The low bits, and whether the exact result is another number.
pub fn overflowing(op: Overflowing, t: Type, a: Bits, b: Bits) -> (Bits, bool) {
    use Overflowing::*;
    let (x, y) = (signed(t, a), signed(t, b));
    // The exact result, or nothing if not even 128 bits hold it.
    let signed_one = |v: Option<i128>| (v, v.is_none_or(|v| v < least(t) || v > most(t)));
    let unsigned = |v: Option<u128>| v.is_none_or(|v| v > mask(t));
    let (low, over) = match op {
        AddSigned => (a.wrapping_add(b), signed_one(x.checked_add(y)).1),
        SubSigned => (a.wrapping_sub(b), signed_one(x.checked_sub(y)).1),
        MulSigned => (a.wrapping_mul(b), signed_one(x.checked_mul(y)).1),
        AddUnsigned => (a.wrapping_add(b), unsigned(a.checked_add(b))),
        SubUnsigned => (a.wrapping_sub(b), a < b),
        MulUnsigned => (a.wrapping_mul(b), unsigned(a.checked_mul(b))),
    };
    (low & mask(t), over)
}

pub fn holds(op: Compare, t: Type, a: Bits, b: Bits) -> bool {
    let (x, y) = (signed(t, a), signed(t, b));
    match op {
        Compare::Equal => a == b,
        Compare::NotEqual => a != b,
        Compare::LessSigned => x < y,
        Compare::LessEqualSigned => x <= y,
        Compare::GreaterSigned => x > y,
        Compare::GreaterEqualSigned => x >= y,
        Compare::LessUnsigned => a < b,
        Compare::LessEqualUnsigned => a <= b,
        Compare::GreaterUnsigned => a > b,
        Compare::GreaterEqualUnsigned => a >= b,
    }
}
pub fn float_holds(op: FloatCompare, t: Type, a: Bits, b: Bits) -> bool {
    let (x, y) = (wide(t, a), wide(t, b));
    match op {
        FloatCompare::Equal => x == y,
        FloatCompare::NotEqual => x != y,
        FloatCompare::Less => x < y,
        FloatCompare::LessEqual => x <= y,
        FloatCompare::Greater => x > y,
        FloatCompare::GreaterEqual => x >= y,
    }
}

/// What the comparison of two vectors gives: lanes of integers of the same size.
pub fn truth(ty: Type) -> Type {
    match ty {
        Type::Vector(l, n) => Type::Vector(match l {
            Lane::F32 => Lane::I32,
            Lane::F64 => Lane::I64,
            l => l,
        }, n),
        _ => Type::I8,
    }
}
fn truths(ty: Type, a: Bits, b: Bits, f: impl Fn(Type, Bits, Bits) -> bool) -> Option<Bits> {
    // A lane is all ones; the `i8` for scalars is 1.
    let yes = if let Type::Vector(..) = ty { Bits::MAX } else { 1 };
    lanes(ty, truth(ty), a, b, |t, a, b| Some(if f(t, a, b) { yes } else { 0 }))
}
pub fn compare(op: Compare, ty: Type, a: Bits, b: Bits) -> Option<Bits> {
    truths(ty, a, b, |t, a, b| holds(op, t, a, b))
}
pub fn float_compare(op: FloatCompare, ty: Type, a: Bits, b: Bits) -> Option<Bits> {
    truths(ty, a, b, |t, a, b| float_holds(op, t, a, b))
}

pub fn convert(how: Convert, from: Type, to: Type, a: Bits) -> Option<Bits> {
    if from.size() > 16 || to.size() > 16 {
        return None;
    }
    let x = signed(from, a);
    let float = |single: f32, double: f64| if to == Type::F32 { single.to_bits() as Bits } else { double.to_bits() as Bits };
    let v = wide(from, a);
    let out = match how {
        Convert::Reduce | Convert::ExtendUnsigned | Convert::Bits | Convert::PtrToInt | Convert::IntToPtr | Convert::Space => a,
        Convert::ExtendSigned => x as Bits,
        Convert::Promote | Convert::Demote => float(v as f32, v),
        Convert::FromSigned => float(x as f32, x as f64),
        Convert::FromUnsigned => float(a as f32, a as f64),
        // `as` rounds toward zero, clamps to 128 bits and makes 0 of NaN.
        Convert::ToSigned => (v as i128).clamp(least(to), most(to)) as Bits,
        Convert::ToUnsigned => (v as u128).min(mask(to)),
    };
    Some(out & mask(to))
}

/// What a pure operation gives if its operands are known. Two results come from operations that say
/// whether they overflow. Nothing if the program would be undefined, or if it needs more than numbers.
pub fn evaluate(op: &Op, ty: impl Fn(Value) -> Type, known: impl Fn(Value) -> Option<Bits>) -> Option<(Bits, Option<Bits>)> {
    let lane = |v: Bits, t: Type, i: u8| v >> (i as u32 * t.bits()) & mask(t);
    let one = match op {
        Op::Int(_, n) => *n,
        Op::Float(_, n) => *n as Bits,
        Op::Unary(op, a) => unary(*op, ty(*a), known(*a)?)?,
        Op::Binary(op, a, b) => binary(*op, ty(*a), known(*a)?, known(*b)?)?,
        Op::Overflowing(op, a, b) => {
            let (low, over) = overflowing(*op, ty(*a), known(*a)?, known(*b)?);
            return Some((low, Some(over as Bits)));
        }
        Op::Compare(op, a, b) => compare(*op, ty(*a), known(*a)?, known(*b)?)?,
        Op::FloatCompare(op, a, b) => float_compare(*op, ty(*a), known(*a)?, known(*b)?)?,
        Op::Select(c, a, b) => known(if known(*c)? != 0 { *a } else { *b })?,
        Op::Convert(how, a, to) => convert(*how, ty(*a), *to, known(*a)?)?,
        Op::Offset(p, n, step) => {
            let (p, n) = (known(*p)?, known(*n)?);
            p.wrapping_add((signed(Type::I64, n) as Bits).wrapping_mul(*step as Bits)) & mask(Type::I64)
        }
        Op::Splat(a, n) if ty(*a).size() * *n as u32 <= 16 => (0..*n).fold(0, |v, i| v | known(*a).unwrap_or(0) << (i as u32 * ty(*a).bits())),
        Op::Lane(a, i) if ty(*a).size() <= 16 => lane(known(*a)?, ty(*a).lane(), *i),
        Op::WithLane(a, i, b) if ty(*a).size() <= 16 => {
            let (t, at) = (ty(*b), *i as u32 * ty(*b).bits());
            known(*a)? & !(mask(t) << at) | known(*b)? << at
        }
        Op::Shuffle(a, b, picks) if ty(*a).size() <= 16 => {
            let Type::Vector(l, n) = ty(*a) else { return None };
            if picks.len() as u32 * l.of().size() > 16 {
                return None;
            }
            let (x, y) = (known(*a)?, known(*b)?);
            picks.iter().enumerate().fold(0, |v, (i, p)| {
                let from = if *p < n { lane(x, l.of(), *p) } else { lane(y, l.of(), *p - n) };
                v | from << (i as u32 * l.of().bits())
            })
        }
        _ => return None,
    };
    if let Op::Splat(a, _) = op {
        known(*a)?;
    }
    Some((one, None))
}
