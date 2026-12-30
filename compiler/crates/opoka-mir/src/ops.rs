//! The operations that the compiler provides: the methods of numbers, conversions, and what the
//! library declares in its `extern "intrinsic"` blocks.

use crate::build::Builder;
use crate::layout::Layout;
use crate::mir::*;
use opoka_types::hir::Op;
use opoka_types::ty::*;
use std::rc::Rc;

impl Builder<'_, '_, '_> {
    fn some(&mut self, to: Place, v: Operand) {
        self.assign(to, Rvalue::New(1, vec![(0, v)]));
    }
    fn none(&mut self, to: Place) {
        self.assign(to, Rvalue::New(0, Vec::new()));
    }
    fn int_ty(&self, t: Ty) -> Option<Int> {
        if let TyKind::Int(i) = *self.kind(t) { Some(i) } else { None }
    }
    /// Runs one of two pieces of code by a condition.
    pub fn choose(&mut self, cond: Operand, yes: impl FnOnce(&mut Self), no: impl FnOnce(&mut Self)) {
        let (_, other) = self.branch(cond);
        let done = self.block();
        yes(self);
        self.goto(done);
        self.start(other);
        no(self);
        self.goto(done);
        self.start(done);
    }
    /// How far to shift, as a number of another type. A type with fewer bits gets its own width in place of
    /// a number that it might not hold, so that the shift still traps.
    pub(crate) fn shift_count(&mut self, y: Operand, ty: Ty) -> Operand {
        let from = self.operand_ty(&y);
        let (TyKind::Int(a), TyKind::Int(b)) = (&*self.kind(from), &*self.kind(ty)) else { unreachable!("a count is an integer") };
        let (a, b) = (*a, *b);
        if a.bits() <= b.bits() {
            return self.value(Rvalue::Convert(Convert::Int, y), ty);
        }
        // Without a sign, a negative number is a large one.
        let unsigned = self.cx.types.int(Int::U(a.bits() as u8));
        let y = self.value(Rvalue::Convert(Convert::Int, y), unsigned);
        let width = self.int(b.bits() as u128, unsigned);
        let fits = self.compare(BinOp::Lt, y.clone(), width);
        let low = self.value(Rvalue::Convert(Convert::Int, y), ty);
        let far = self.int(b.bits() as u128, ty);
        self.select(fits, low, far, ty)
    }
    fn select(&mut self, cond: Operand, a: Operand, b: Operand, ty: Ty) -> Operand {
        let to = self.temp(ty);
        let (x, y) = (to.clone(), to.clone());
        self.choose(cond, |s| s.assign(x, Rvalue::Use(a)), |s| s.assign(y, Rvalue::Use(b)));
        Operand::Copy(to)
    }
    fn either(&mut self, a: Operand, b: Operand) -> Operand {
        let ty = self.bool();
        self.binary(BinOp::Or, a, b, ty)
    }
    fn both(&mut self, a: Operand, b: Operand) -> Operand {
        let ty = self.bool();
        self.binary(BinOp::And, a, b, ty)
    }
    fn is_negative(&mut self, a: Operand, i: Int) -> Operand {
        if !i.signed() {
            let ty = self.bool();
            return self.int(0, ty);
        }
        let ty = self.cx.types.int(i);
        let zero = self.int(0, ty);
        self.compare(BinOp::Lt, a, zero)
    }

    /// The result modulo 2^N, and whether it is not the exact one. A division that has no result, or
    /// a shift that is too far, gives 0.
    fn overflowing(&mut self, op: BinOp, a: Operand, b: Operand, i: Int) -> (Operand, Operand) {
        let (ty, bool_) = (self.cx.types.int(i), self.bool());
        let (a, b) = (self.keep(a), self.keep(b));
        match op {
            BinOp::Add | BinOp::Sub | BinOp::Mul => {
                let (value, overflow) = (self.temp(ty), self.temp(bool_));
                self.push(StmtKind::Overflowing { op, a, b, value: value.clone(), overflow: overflow.clone() });
                (Operand::Copy(value), Operand::Copy(overflow))
            }
            BinOp::Div | BinOp::Rem => {
                let zero = self.int(0, ty);
                let mut bad = self.compare(BinOp::Eq, b.clone(), zero.clone());
                if i.signed() {
                    let (least, minus) = (self.int(i.min() as u128, ty), self.int(u128::MAX, ty));
                    let x = self.compare(BinOp::Eq, a.clone(), least);
                    let y = self.compare(BinOp::Eq, b.clone(), minus);
                    let z = self.both(x, y);
                    bad = self.either(bad, z);
                }
                let value = self.temp(ty);
                let (v, w) = (value.clone(), value.clone());
                self.choose(bad.clone(), |s| s.assign(v, Rvalue::Use(zero)), |s| s.assign(w, Rvalue::Binary(op, a, b)));
                (Operand::Copy(value), bad)
            }
            _ => {
                let far = self.too_far(b.clone(), i);
                let amount = self.amount(b, i);
                let v = self.binary(op, a, amount, ty);
                (v, far)
            }
        }
    }
    fn keep(&mut self, a: Operand) -> Operand {
        match a {
            Operand::Const(..) => a,
            a => {
                let ty = self.operand_ty(&a);
                self.value(Rvalue::Use(a), ty)
            }
        }
    }
    /// Whether a shift amount is not less than the width.
    fn too_far(&mut self, b: Operand, i: Int) -> Operand {
        let unsigned = self.cx.types.int(i.unsigned());
        let b = self.value(Rvalue::Convert(Convert::Int, b), unsigned);
        // A width that the type cannot hold is larger than every amount.
        if i.bits() as u128 > i.unsigned().max() {
            let ty = self.bool();
            return self.int(0, ty);
        }
        let width = self.int(i.bits() as u128, unsigned);
        self.compare(BinOp::Ge, b, width)
    }
    /// A shift amount modulo the width.
    fn amount(&mut self, b: Operand, i: Int) -> Operand {
        let (ty, unsigned) = (self.cx.types.int(i), self.cx.types.int(i.unsigned()));
        if i.bits() as u128 > i.unsigned().max() {
            return b;
        }
        let b = self.value(Rvalue::Convert(Convert::Int, b), unsigned);
        // Division takes long, and for 128 bits a function does it, which shifts itself.
        let mask = i.bits().is_power_of_two();
        let width = self.int(i.bits() as u128 - mask as u128, unsigned);
        let rest = self.binary(if mask { BinOp::And } else { BinOp::Rem }, b, width, unsigned);
        self.value(Rvalue::Convert(Convert::Int, rest), ty)
    }

    /// Whether a value of one integer type is a value of another.
    fn fits(&mut self, v: Operand, from: Int, to: Int) -> Operand {
        let (ty, bool_) = (self.cx.types.int(from), self.bool());
        let mut holds = self.int(1, bool_);
        if from.min() < to.min() {
            let least = self.int(to.min() as u128, ty);
            holds = self.compare(BinOp::Ge, v.clone(), least);
        }
        if from.max() > to.max() {
            let most = self.int(to.max(), ty);
            let below = self.compare(BinOp::Le, v, most);
            holds = self.both(holds, below);
        }
        holds
    }

    /// A method or a conversion of TYP-7 or TYP-43. The types are the receiver's, or the source and
    /// the target of a conversion.
    pub fn operation(&mut self, to: Place, op: Op, types: &[Ty], args: Vec<Operand>) {
        let mut args = args.into_iter();
        let a = args.next().expect("an operation has an operand");
        let b = args.next();
        let t = types[0];
        let float = matches!(&*self.kind(t), TyKind::Float(_));
        let i = self.int_ty(t).unwrap_or(Int::Usize);
        match (op, b) {
            (Op::Wrapping(op @ (BinOp::Add | BinOp::Sub | BinOp::Mul)), Some(b)) => self.assign(to, Rvalue::Binary(op, a, b)),
            (Op::Wrapping(op @ (BinOp::Div | BinOp::Rem)), Some(b)) => {
                let (a, b) = (self.keep(a), self.keep(b));
                let zero = self.int(0, t);
                let fine = self.compare(BinOp::Ne, b.clone(), zero);
                self.assert(fine, Trap::DivideByZero);
                let (v, _) = self.overflowing(op, a.clone(), b, i);
                // `MIN / -1` wraps around to `MIN`, and leaves no remainder.
                if i.signed() && op == BinOp::Div {
                    let least = self.int(i.min() as u128, t);
                    let zero = self.int(0, t);
                    let x = self.compare(BinOp::Eq, a, least.clone());
                    let y = self.compare(BinOp::Eq, v.clone(), zero);
                    let wraps = self.both(x, y);
                    let v = self.select(wraps, least, v, t);
                    return self.assign(to, Rvalue::Use(v));
                }
                self.assign(to, Rvalue::Use(v));
            }
            (Op::Wrapping(op), Some(b)) => {
                let b = self.amount(b, i);
                self.assign(to, Rvalue::Binary(op, a, b));
            }
            (Op::Checked(op), Some(b)) => {
                let (v, bad) = self.overflowing(op, a, b, i);
                let (x, y) = (to.clone(), to);
                self.choose(bad, |s| s.none(x), |s| s.some(y, v));
            }
            (Op::Saturating(op), Some(b)) => {
                let (a, b) = (self.keep(a), self.keep(b));
                let (v, over) = self.overflowing(op, a.clone(), b.clone(), i);
                let (least, most) = (self.int(i.min() as u128, t), self.int(i.max(), t));
                let limit = match (i.signed(), op) {
                    (false, BinOp::Sub) => least,
                    (false, _) => most,
                    (true, BinOp::Mul) => {
                        let (x, y, bool_) = (self.is_negative(a, i), self.is_negative(b, i), self.bool());
                        let differ = self.binary(BinOp::Xor, x, y, bool_);
                        self.select(differ, least, most, t)
                    }
                    (true, _) => {
                        let down = self.is_negative(a, i);
                        self.select(down, least, most, t)
                    }
                };
                let v = self.select(over, limit, v, t);
                self.assign(to, Rvalue::Use(v));
            }
            (Op::Overflowing(op), Some(b)) => {
                if matches!(op, BinOp::Div | BinOp::Rem) {
                    let (a, b) = (self.keep(a), self.keep(b));
                    let zero = self.int(0, t);
                    let fine = self.compare(BinOp::Ne, b.clone(), zero);
                    self.assert(fine, Trap::DivideByZero);
                    let (v, over) = self.overflowing(op, a.clone(), b, i);
                    let v = if i.signed() && op == BinOp::Div { self.select(over.clone(), a, v, t) } else { v };
                    return self.assign(to, Rvalue::New(0, vec![(0, v), (1, over)]));
                }
                let (v, over) = self.overflowing(op, a, b, i);
                self.assign(to, Rvalue::New(0, vec![(0, v), (1, over)]));
            }
            (Op::WrappingNeg, _) => self.assign(to, Rvalue::Neg(a)),
            (Op::CheckedNeg | Op::OverflowingNeg, _) => {
                let zero = self.int(0, t);
                let (v, over) = self.overflowing(BinOp::Sub, zero, a, i);
                if op == Op::OverflowingNeg {
                    return self.assign(to, Rvalue::New(0, vec![(0, v), (1, over)]));
                }
                let (x, y) = (to.clone(), to);
                self.choose(over, |s| s.none(x), |s| s.some(y, v));
            }
            (Op::Abs, _) if float => self.assign(to, Rvalue::Math(op, a)),
            (Op::Abs | Op::UnsignedAbs, _) => {
                let a = self.keep(a);
                let down = self.is_negative(a.clone(), i);
                let (x, y, plain) = (to.clone(), to, a.clone());
                if op == Op::Abs {
                    self.choose(down, |s| s.assign(x, Rvalue::CheckedNeg(a)), |s| s.assign(y, Rvalue::Use(plain)));
                } else {
                    let negated = self.value(Rvalue::Neg(a), t);
                    self.choose(down, |s| s.assign(x, Rvalue::Convert(Convert::Int, negated)), |s| s.assign(y, Rvalue::Convert(Convert::Int, plain)));
                }
            }
            (Op::RotateLeft | Op::RotateRight, Some(b)) => {
                // Two shifts of the bits as an unsigned number; by 0, the second would be too far.
                let (u, u32_) = (self.cx.types.int(i.unsigned()), self.cx.types.int(Int::U(32)));
                let width = self.int(i.bits() as u128, u32_);
                let n = self.binary(BinOp::Rem, b, width.clone(), u32_);
                let zero = self.int(0, u32_);
                let none = self.compare(BinOp::Eq, n.clone(), zero);
                let a = self.keep(a);
                let (x, y, same) = (to.clone(), to, a.clone());
                self.choose(
                    none,
                    |s| s.assign(x, Rvalue::Use(same)),
                    |s| {
                        let rest = s.binary(BinOp::Sub, width, n.clone(), u32_);
                        let bits = s.value(Rvalue::Convert(Convert::Int, a), u);
                        let (n, rest) = (s.value(Rvalue::Convert(Convert::Int, n), u), s.value(Rvalue::Convert(Convert::Int, rest), u));
                        let (left, right) = if op == Op::RotateLeft { (n, rest) } else { (rest, n) };
                        let high = s.binary(BinOp::Shl, bits.clone(), left, u);
                        let low = s.binary(BinOp::Shr, bits, right, u);
                        let v = s.binary(BinOp::Or, high, low, u);
                        s.assign(y, Rvalue::Convert(Convert::Int, v));
                    },
                );
            }
            (Op::Min | Op::Max, Some(b)) => {
                let (a, b) = (self.keep(a), self.keep(b));
                let first = self.compare(if op == Op::Min { BinOp::Lt } else { BinOp::Gt }, a.clone(), b.clone());
                // Of a number and NaN, the number is taken.
                let first = if float { let nan = self.compare(BinOp::Ne, b.clone(), b.clone()); self.either(first, nan) } else { first };
                let v = self.select(first, a, b, t);
                self.assign(to, Rvalue::Use(v));
            }
            (Op::Pow | Op::CheckedPow | Op::WrappingPow, Some(b)) => self.power(to, op, i, a, b),
            (Op::DivFloor | Op::RemFloor, Some(b)) => {
                let (a, b) = (self.keep(a), self.keep(b));
                let q = self.value(Rvalue::Checked(BinOp::Div, a.clone(), b.clone()), t);
                let back = self.binary(BinOp::Mul, q.clone(), b.clone(), t);
                let r = self.binary(BinOp::Sub, a, back, t);
                let zero = self.int(0, t);
                let uneven = self.compare(BinOp::Ne, r.clone(), zero);
                let (x, y, bool_) = (self.is_negative(r.clone(), i), self.is_negative(b.clone(), i), self.bool());
                let differ = self.binary(BinOp::Xor, x, y, bool_);
                let below = self.both(uneven, differ);
                let (one, plain) = (self.int(1, t), if op == Op::DivFloor { q.clone() } else { r.clone() });
                let moved = if op == Op::DivFloor { self.binary(BinOp::Sub, q, one, t) } else { self.binary(BinOp::Add, r, b, t) };
                let v = self.select(below, moved, plain, t);
                self.assign(to, Rvalue::Use(v));
            }
            (Op::From | Op::Truncate | Op::RoundFrom | Op::ToBits | Op::FromBits, _) => {
                let how = self.conversion(t, types.get(1).copied().unwrap_or(to.ty(&self.mir)), op);
                self.assign(to, Rvalue::Convert(how, a));
            }
            (Op::TryFrom, _) => {
                let a = self.keep(a);
                let target = types[1];
                let holds = match (&*self.kind(t), &*self.kind(target)) {
                    (_, TyKind::Char) => {
                        // Every number up to 0x10ffff except the surrogates.
                        let u32_ = Int::U(32);
                        let ty = self.cx.types.int(u32_);
                        let small = self.fits(a.clone(), i, u32_);
                        let v = self.value(Rvalue::Convert(Convert::Int, a.clone()), ty);
                        let (low, high, most) = (self.int(0xd800, ty), self.int(0xdfff, ty), self.int(0x10_ffff, ty));
                        let (x, y, z) = (self.compare(BinOp::Lt, v.clone(), low), self.compare(BinOp::Gt, v.clone(), high), self.compare(BinOp::Le, v, most));
                        let outside = self.either(x, y);
                        let inside = self.both(outside, z);
                        self.both(small, inside)
                    }
                    (TyKind::Char, _) => {
                        let ty = self.cx.types.int(Int::U(32));
                        let v = self.value(Rvalue::Convert(Convert::Int, a.clone()), ty);
                        let target = self.int_ty(target).expect("a conversion to an integer");
                        self.fits(v, Int::U(32), target)
                    }
                    _ => {
                        let target = self.int_ty(target).expect("a conversion to an integer");
                        self.fits(a.clone(), i, target)
                    }
                };
                let v = self.value(Rvalue::Convert(Convert::Int, a), target);
                let (x, y) = (to.clone(), to);
                self.choose(holds, |s| s.some(x, v), |s| s.none(y));
            }
            (Op::Saturate, _) if float => self.assign(to, Rvalue::Convert(Convert::FloatToInt, a)),
            (Op::Saturate, _) => {
                let target = self.int_ty(types[1]).expect("a conversion to an integer");
                let a = self.keep(a);
                let mut v = self.value(Rvalue::Convert(Convert::Int, a.clone()), types[1]);
                if i.min() < target.min() {
                    let (least, low) = (self.int(target.min() as u128, t), self.int(target.min() as u128, types[1]));
                    let below = self.compare(BinOp::Lt, a.clone(), least);
                    v = self.select(below, low, v, types[1]);
                }
                if i.max() > target.max() {
                    let (most, high) = (self.int(target.max(), t), self.int(target.max(), types[1]));
                    let above = self.compare(BinOp::Gt, a, most);
                    v = self.select(above, high, v, types[1]);
                }
                self.assign(to, Rvalue::Use(v));
            }
            (Op::TryTruncate, _) => {
                let target = self.int_ty(types[1]).expect("a conversion to an integer");
                let a = self.keep(a);
                // The part before the point is compared with powers of two, which floats hold exactly.
                let high = 2f64.powi(target.bits() as i32 - target.signed() as i32);
                let whole = self.value(Rvalue::Math(Op::Trunc, a.clone()), t);
                let low = Operand::Const(Constant::Float(if target.signed() { -high } else { 0.0 }), t);
                let high = Operand::Const(Constant::Float(high), t);
                let (x, y) = (self.compare(BinOp::Ge, whole.clone(), low), self.compare(BinOp::Lt, whole, high));
                let holds = self.both(x, y);
                let v = self.value(Rvalue::Convert(Convert::FloatToInt, a), types[1]);
                let (x, y) = (to.clone(), to);
                self.choose(holds, |s| s.some(x, v), |s| s.none(y));
            }
            (Op::IsNan, _) => {
                let a = self.keep(a);
                self.assign(to, Rvalue::Binary(BinOp::Ne, a.clone(), a));
            }
            (Op::IsInfinite, _) => {
                let size = self.value(Rvalue::Math(Op::Abs, a), t);
                self.assign(to, Rvalue::Binary(BinOp::Eq, size, Operand::Const(Constant::Float(f64::INFINITY), t)));
            }
            (Op::ArraySpan | Op::ArraySpanMut, _) => {
                let TyKind::Array(e, n) = &*self.kind(t) else { return self.give_up("this is not an array") };
                let n = if let Const::Value(n) = n { self.size(*n) } else { Operand::Const(Constant::Unknown, self.usize()) };
                let pointer = self.mk(TyKind::Ptr(*e));
                let first = self.value(Rvalue::Convert(Convert::Bits, a), pointer);
                self.assign(to, Rvalue::View(first, n));
            }
            (Op::ArrayLen, _) => {
                let n = if let TyKind::Array(_, Const::Value(n)) = &*self.kind(t) { self.size(*n) } else { Operand::Const(Constant::Unknown, self.usize()) };
                self.assign(to, Rvalue::Use(n));
            }
            (op, _) => self.assign(to, Rvalue::Math(op, a)),
        }
    }

    fn conversion(&self, from: Ty, to: Ty, op: Op) -> Convert {
        match (&*self.kind(from), &*self.kind(to)) {
            _ if matches!(op, Op::ToBits | Op::FromBits) => Convert::Bits,
            (TyKind::Float(_), TyKind::Float(_)) => Convert::Float,
            (_, TyKind::Float(_)) => Convert::IntToFloat,
            _ => Convert::Int,
        }
    }

    /// Powers are calculated in 128 bits and then brought into the type.
    fn power(&mut self, to: Place, op: Op, i: Int, a: Operand, n: Operand) {
        let wide = if i.signed() { Int::I(128) } else { Int::U(128) };
        let (ty, wide_ty) = (self.cx.types.int(i), self.cx.types.int(wide));
        let a = self.value(Rvalue::Convert(Convert::Int, a), wide_ty);
        if op == Op::WrappingPow {
            let u = self.cx.types.int(Int::U(128));
            let a = self.value(Rvalue::Convert(Convert::Int, a), u);
            let f = self.library("core.num.wrapping_power", Vec::new());
            let v = self.call_value(Callee::Direct(f), vec![a, n], u);
            return self.assign(to, Rvalue::Convert(Convert::Int, v));
        }
        let option = self.cx.lang("Option").expect("the library has Option");
        let option_ty = self.mk(TyKind::Adt(option, vec![Arg::Ty(wide_ty)]));
        let f = self.library(if i.signed() { "core.num.signed_power" } else { "core.num.unsigned_power" }, Vec::new());
        let result = self.temp(option_ty);
        self.call(Callee::Direct(f), vec![a, n], result.clone());
        let (u32_, bool_) = (self.cx.types.int(Int::U(32)), self.bool());
        let which = self.value(Rvalue::Variant(result.clone()), u32_);
        let holds = self.value(Rvalue::Convert(Convert::Int, which), bool_);
        let v = Operand::Copy(result.then(Proj::Variant(1), option_ty).then(Proj::Field(0), wide_ty));
        // The payload is only looked at when it is there.
        let fine = self.temp(bool_);
        let (x, y) = (fine.clone(), fine.clone());
        let w = v.clone();
        self.choose(
            holds,
            |s| {
                let f = s.fits(w, wide, i);
                s.assign(x, Rvalue::Use(f));
            },
            |s| {
                let no = s.int(0, bool_);
                s.assign(y, Rvalue::Use(no));
            },
        );
        if op == Op::Pow {
            self.assert(Operand::Copy(fine), Trap::Overflow(BinOp::Mul));
            return self.assign(to, Rvalue::Convert(Convert::Int, v));
        }
        let (x, y) = (to.clone(), to);
        self.choose(
            Operand::Copy(fine),
            |s| {
                let v = s.value(Rvalue::Convert(Convert::Int, v), ty);
                s.some(x, v);
            },
            |s| s.none(y),
        );
    }

    fn layout_of(&mut self, t: Ty) -> Option<Rc<Layout>> {
        if !self.concrete {
            return None;
        }
        match self.layouts.of(t) {
            Ok(l) => Some(l),
            Err(_) => {
                self.give_up(format!("`{}` has no size that is known, or it is larger than memory", self.cx.show(t)));
                None
            }
        }
    }

    /// A function of an `extern "intrinsic"` block of the library.
    pub fn intrinsic(&mut self, to: Place, name: &str, types: &[Arg], args: Vec<Operand>, pos: Pos) {
        if let ("has_feature" | "feature_number", Some(Operand::Const(Constant::Str(asked), _))) = (name, args.first()) {
            self.pos = pos;
            return self.feature(to, name == "feature_number", asked);
        }
        self.pos = pos;
        let t = types.first().and_then(Arg::ty).unwrap_or(self.unit());
        let unit = |s: &mut Self, to: Place| s.assign(to, Rvalue::New(0, Vec::new()));
        let mut args = args.into_iter();
        let mut next = || args.next().expect("the declaration has this parameter");
        let known = |s: &Self, v: Option<u64>| Operand::Const(v.map_or(Constant::Unknown, |v| Constant::Int(v as u128)), s.usize());
        match name {
            "size_of_type" => {
                let l = self.layout_of(t);
                let v = known(self, l.map(|l| l.size));
                self.assign(to, Rvalue::Use(v));
            }
            "align_of_type" => {
                let l = self.layout_of(t);
                let v = known(self, l.map(|l| l.align));
                self.assign(to, Rvalue::Use(v));
            }
            "type_name_of" => {
                let v = if self.concrete { self.text(&self.cx.show(self.cx.looser(t))) } else { Operand::Const(Constant::Unknown, self.mk(TyKind::Str)) };
                self.assign(to, Rvalue::Use(v));
            }
            "needs_drop_type" => {
                let v = self.int(self.layouts.needs_drop(t) as u128, self.bool());
                self.assign(to, Rvalue::Use(v));
            }
            "variant_of" => {
                let r = self.hold_next(next());
                self.assign(to, Rvalue::Variant(r.then(Proj::Deref, t)));
            }
            "forget_value" => {
                // Nothing ever ends this local.
                let ty = self.ty(t);
                let l = self.local(ty, None);
                self.assign(Place::of(l), Rvalue::Use(next()));
                unit(self, to);
            }
            "ptr_read" => {
                let p = self.hold_next(next());
                let from = p.then(Proj::Deref, self.cx.types.plain(t));
                self.assign(to, Rvalue::Use(Operand::Move(from)));
            }
            "volatile_read" => self.assign(to, Rvalue::VolatileLoad(next())),
            "ptr_write" => {
                let p = self.hold_next(next());
                let v = next();
                self.assign(p.then(Proj::Deref, self.cx.types.plain(t)), Rvalue::Use(v));
                unit(self, to);
            }
            "volatile_write" => {
                let (p, v) = (next(), next());
                self.push(StmtKind::VolatileStore(p, v));
                unit(self, to);
            }
            "atomic_store" => {
                let (p, v, order) = (next(), next(), next());
                self.push(StmtKind::AtomicStore(p, v, order));
                unit(self, to);
            }
            "atomic_fence" | "atomic_signal_fence" => {
                self.push(StmtKind::Fence(next(), name == "atomic_signal_fence"));
                unit(self, to);
            }
            "ptr_add" => {
                let (p, n) = (next(), next());
                self.assign(to, Rvalue::Offset(p, n));
            }
            "ptr_cast" if self.layouts.is_fat(t) && !self.layouts.is_fat(types.get(1).and_then(Arg::ty).unwrap_or(t)) => self.assign(to, Rvalue::ViewPtr(next())),
            "ptr_addr" if self.layouts.is_fat(t) => {
                let bytes = self.bytes();
                let thin = self.value(Rvalue::ViewPtr(next()), bytes);
                self.assign(to, Rvalue::Convert(Convert::Bits, thin));
            }
            "ptr_cast" | "ptr_const" | "ptr_mut" | "ptr_of" | "ptr_ref" | "ptr_ref_mut" | "ptr_addr" | "ptr_from_addr" => self.assign(to, Rvalue::Convert(Convert::Bits, next())),
            "ptr_copy" => {
                let (a, b, count) = (next(), next(), next());
                self.push(StmtKind::CopyMemory { to: a, from: b, count, ty: self.cx.types.plain(t) });
                unit(self, to);
            }
            "ptr_fill" => {
                let (a, byte, count) = (next(), next(), next());
                self.push(StmtKind::FillMemory { to: a, byte, count, ty: self.cx.types.plain(t) });
                unit(self, to);
            }
            "drop_in_place" => {
                let p = self.hold_next(next());
                if self.needs_drop(t) {
                    let after = self.block();
                    self.end(Term::Drop(p.then(Proj::Deref, self.cx.types.plain(t)), after));
                    self.start(after);
                }
                unit(self, to);
            }
            "size_of_value" => self.assign(to, Rvalue::SizeOf(next())),
            "align_of_value" => self.assign(to, Rvalue::AlignOf(next())),
            "span_make" | "span_mut_make" => {
                let (p, n) = (next(), next());
                self.assign(to, Rvalue::View(p, n));
            }
            "span_ptr" => self.assign(to, Rvalue::ViewPtr(next())),
            "span_len" => self.assign(to, Rvalue::ViewLen(next())),
            "span_mut_view" => {
                let r = self.hold_next(next());
                let ty = self.target_ty(r.ty(&self.mir));
                self.assign(to, Rvalue::Convert(Convert::Bits, Operand::Copy(r.then(Proj::Deref, ty))));
            }
            "str_make" | "str_view" => self.assign(to, Rvalue::Convert(Convert::Bits, next())),
            "char_make" => self.assign(to, Rvalue::Convert(Convert::Int, next())),
            "spin_hint" => {
                self.push(StmtKind::SpinHint);
                unit(self, to);
            }
            "atomic_load" => {
                let (p, order) = (next(), next());
                self.assign(to, Rvalue::AtomicLoad(p, order));
            }
            "atomic_swap" | "atomic_add" | "atomic_sub" | "atomic_and" | "atomic_or" | "atomic_xor" | "atomic_min" | "atomic_max" => {
                let op = match name {
                    "atomic_swap" => AtomicOp::Swap,
                    "atomic_add" => AtomicOp::Add,
                    "atomic_sub" => AtomicOp::Sub,
                    "atomic_and" => AtomicOp::And,
                    "atomic_or" => AtomicOp::Or,
                    "atomic_xor" => AtomicOp::Xor,
                    "atomic_min" => AtomicOp::Min,
                    _ => AtomicOp::Max,
                };
                let (p, v, order) = (next(), next(), next());
                self.assign(to, Rvalue::Atomic(op, p, v, order));
            }
            // The value before, and whether it was the expected one.
            "atomic_exchange_if" => {
                let (p, expected, new, success, failure) = (next(), next(), next(), next(), next());
                let ty = self.ty(t);
                let expected = self.hold(expected);
                let before = self.temp(ty);
                self.assign(before.clone(), Rvalue::AtomicExchangeIf(Box::new([p, Operand::Copy(expected.clone()), new, success, failure])));
                let same = self.compare(BinOp::Eq, Operand::Copy(before.clone()), Operand::Copy(expected));
                self.assign(to, Rvalue::New(0, vec![(0, Operand::Copy(before)), (1, same)]));
            }
            // Only code for a function that can pause knows what these are (`tasks`).
            "task_pause" | "task_context" => {
                let f = Callee::Direct(self.library(&format!("core.task.{name}"), Vec::new()));
                self.call(f, Vec::new(), to);
            }
            // The frame is one of `core.task.body`, for the function that the types name.
            "task_size" | "task_align" | "task_begin" | "task_resume" => {
                let body = Box::new(self.library("core.task.body", types.to_vec()));
                let bytes = self.mk(TyKind::PtrMut(self.cx.types.int(Int::U(8))));
                let frame = self.value(Rvalue::Convert(Convert::Bits, next()), bytes);
                match name {
                    "task_size" => self.call(Callee::Direct(Instance::Task(Task::Size, body)), Vec::new(), to),
                    "task_align" => self.call(Callee::Direct(Instance::Task(Task::Align, body)), Vec::new(), to),
                    "task_begin" => self.call(Callee::Direct(Instance::Task(Task::Begin, body)), vec![frame, next()], to),
                    _ => {
                        let u32_ = self.cx.types.int(Int::U(32));
                        let how = self.call_value(Callee::Direct(Instance::Task(Task::Resume, body)), vec![frame, next(), next()], u32_);
                        let done = self.int(crate::tasks::RETURNED, u32_);
                        self.assign(to, Rvalue::Binary(BinOp::Eq, how, done));
                    }
                }
            }
            // A call whose effects are counted elsewhere.
            "call_operand" | "call_sink" => {
                let f = next();
                let list = vec![next(), next()];
                let TyKind::Fn(sig) = &*self.kind(self.operand_ty(&f)) else { return self.give_up("this is not a function pointer") };
                self.call(Callee::Pointer(f, sig.clone()), list, to);
            }
            _ => self.give_up(format!("the compiler has no operation `{name}`")),
        }
    }
    /// Whether the processor has a feature, or the number under which `core.arch` finds it. What the whole build
    /// or this function needs is there, and what belongs to other processors is not.
    fn feature(&mut self, to: Place, number: bool, name: &str) {
        let target = self.cx.build.target;
        let found = opoka_target::Feature::named(target.arch, name);
        let known = |s: &Self| s.cx.build.features.has(name) || s.features.has(name);
        let r = match found {
            Some(x) if number => Rvalue::Use(self.int(x.number() as u128, self.cx.types.mk(TyKind::Int(Int::U(32))))),
            Some(x) if !known(self) && opoka_target::Features::default().add(target, name).is_ok() => Rvalue::HasFeature(x),
            _ => Rvalue::Use(self.int((found.is_some() && known(self)) as u128, self.bool())),
        };
        self.assign(to, r);
    }
    fn hold_next(&mut self, o: Operand) -> Place {
        self.hold(o)
    }
}
