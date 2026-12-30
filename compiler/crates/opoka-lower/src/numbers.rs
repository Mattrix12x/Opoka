//! Arithmetic. A number of N bits is kept extended to its container of 8, 16, 32, 64 or 128 bits, as
//! its type extends, and every operation leaves it so.

use crate::function::{low, Body, Val};
use crate::unit::{comparison, Answer, Class};
use opoka_lir as lir;
use opoka_lir::{Binary, Compare, FloatCompare, Overflowing, Type, Unary, Value};
use opoka_mir::mir::*;
use opoka_types::hir::Op;
use opoka_types::ty::{Int, Ty, TyKind};

impl Body<'_, '_, '_> {
    /// An integer in another container.
    pub fn resize(&mut self, v: Value, to: Type, signed: bool) -> Value {
        let from = self.b.ty(v);
        match from.size().cmp(&to.size()) {
            std::cmp::Ordering::Equal => v,
            std::cmp::Ordering::Greater => self.b.convert(lir::Convert::Reduce, v, to),
            std::cmp::Ordering::Less => self.b.convert(if signed { lir::Convert::ExtendSigned } else { lir::Convert::ExtendUnsigned }, v, to),
        }
    }
    pub fn shift_left(&mut self, v: Value, by: u32) -> Value {
        if by == 0 { v } else { self.b.binary_with(Binary::Shl, v, by as i128) }
    }
    pub fn shift_right(&mut self, v: Value, by: u32, signed: bool) -> Value {
        if by == 0 { v } else { self.b.binary_with(if signed { Binary::ShrSigned } else { Binary::ShrUnsigned }, v, by as i128) }
    }
    /// The low bits of a value, extended to its container.
    pub fn extend(&mut self, v: Value, bits: u32, signed: bool) -> Value {
        let unused = self.b.ty(v).bits().saturating_sub(bits);
        if unused == 0 {
            return v;
        }
        if signed {
            let v = self.shift_left(v, unused);
            return self.shift_right(v, unused, true);
        }
        self.b.binary_with(Binary::And, v, low(bits) as i128)
    }
    pub fn wrap(&mut self, v: Value, i: Int) -> Value {
        self.extend(v, i.bits(), i.signed())
    }

    /// The result modulo 2^N, and whether the exact one is another.
    pub fn overflowing(&mut self, op: BinOp, a: Value, b: Value, i: Int) -> Answer<(Value, Value)> {
        let signed = i.signed();
        // In a container with room to spare, a sum cannot overflow the container.
        let spare = self.b.ty(a).bits() > i.bits();
        let (v, over) = match op {
            BinOp::Add if spare => (self.b.binary(Binary::Add, a, b), None),
            BinOp::Sub if spare => (self.b.binary(Binary::Sub, a, b), None),
            _ => {
                let op = match (op, signed) {
                    (BinOp::Add, true) => Overflowing::AddSigned,
                    (BinOp::Add, false) => Overflowing::AddUnsigned,
                    (BinOp::Sub, true) => Overflowing::SubSigned,
                    (BinOp::Sub, false) => Overflowing::SubUnsigned,
                    (BinOp::Mul, true) => Overflowing::MulSigned,
                    (BinOp::Mul, false) => Overflowing::MulUnsigned,
                    _ => return Err(self.unit.failed("this operation does not overflow")),
                };
                let (v, o) = self.b.overflowing(op, a, b);
                (v, Some(o))
            }
        };
        if !spare {
            return Ok((v, over.expect("the operation says it")));
        }
        let w = self.wrap(v, i);
        let lost = self.b.compare(Compare::NotEqual, v, w);
        Ok((w, match over {
            Some(o) => self.b.binary(Binary::Or, o, lost),
            None => lost,
        }))
    }

    /// Two operands and an operator. With a position, what TYP-6 says traps there.
    pub fn binary(&mut self, op: BinOp, a: &Operand, b: &Operand, checked: Option<Pos>) -> Answer<Val> {
        let ty = self.operand_ty(a);
        let literal = if let Operand::Const(Constant::Int(v), _) = b { Some(*v) } else { None };
        let (x, y) = (self.one(a)?, self.one(b)?);
        if self.b.ty(x).is_float() {
            return Ok(Val::One(self.float(op, x, y)?));
        }
        let i = self.int_of(ty).ok_or_else(|| self.unit.failed("arithmetic on something that is not a number"))?;
        let signed = i.signed();
        if let Some(c) = comparison(op, signed) {
            return Ok(Val::One(self.b.compare(c, x, y)));
        }
        let by_sign = |yes: Binary, no: Binary| if signed { yes } else { no };
        Ok(Val::One(match op {
            BinOp::And => self.b.binary(Binary::And, x, y),
            BinOp::Or => self.b.binary(Binary::Or, x, y),
            BinOp::Xor => self.b.binary(Binary::Xor, x, y),
            BinOp::Add | BinOp::Sub | BinOp::Mul => match checked {
                Some(pos) => {
                    let (v, over) = self.overflowing(op, x, y, i)?;
                    self.refuse(over, Trap::Overflow(op).text(), pos);
                    v
                }
                None => {
                    let op = match op {
                        BinOp::Add => Binary::Add,
                        BinOp::Sub => Binary::Sub,
                        _ => Binary::Mul,
                    };
                    let v = self.b.binary(op, x, y);
                    self.wrap(v, i)
                }
            },
            BinOp::Div | BinOp::Rem => {
                if let Some(pos) = checked {
                    if literal.is_none_or(|v| v == 0) {
                        let some = self.b.compare_with(Compare::NotEqual, y, 0);
                        self.assert(some, Trap::DivideByZero.text(), pos);
                    }
                    if signed && literal.is_none_or(|v| v == u128::MAX) {
                        let (p, q) = (self.b.compare_with(Compare::Equal, x, i.min()), self.b.compare_with(Compare::Equal, y, -1));
                        let wrong = self.b.binary(Binary::And, p, q);
                        self.refuse(wrong, Trap::Overflow(op).text(), pos);
                    }
                }
                let v = self.b.binary(if op == BinOp::Div { by_sign(Binary::DivSigned, Binary::DivUnsigned) } else { by_sign(Binary::RemSigned, Binary::RemUnsigned) }, x, y);
                self.wrap(v, i)
            }
            _ => {
                if let (Some(pos), true) = (checked, literal.is_none_or(|v| v >= i.bits() as u128)) {
                    // A width that the type cannot hold is larger than every amount.
                    if i.bits() as u128 <= i.unsigned().max() {
                        let fine = self.b.compare_with(Compare::LessUnsigned, y, i.bits() as i128);
                        self.assert(fine, Trap::ShiftTooFar.text(), pos);
                    }
                }
                let v = self.b.binary(if op == BinOp::Shl { Binary::Shl } else { by_sign(Binary::ShrSigned, Binary::ShrUnsigned) }, x, y);
                self.wrap(v, i)
            }
        }))
    }

    fn float(&mut self, op: BinOp, x: Value, y: Value) -> Answer<Value> {
        let c = match op {
            BinOp::Add => return Ok(self.b.binary(Binary::FloatAdd, x, y)),
            BinOp::Sub => return Ok(self.b.binary(Binary::FloatSub, x, y)),
            BinOp::Mul => return Ok(self.b.binary(Binary::FloatMul, x, y)),
            BinOp::Div => return Ok(self.b.binary(Binary::FloatDiv, x, y)),
            BinOp::Rem => return Ok(self.b.binary(Binary::FloatRem, x, y)),
            BinOp::Eq => FloatCompare::Equal,
            BinOp::Ne => FloatCompare::NotEqual,
            BinOp::Lt => FloatCompare::Less,
            BinOp::Le => FloatCompare::LessEqual,
            BinOp::Gt => FloatCompare::Greater,
            BinOp::Ge => FloatCompare::GreaterEqual,
            _ => return Err(self.unit.failed("this operation is not defined for floats")),
        };
        Ok(self.b.float_compare(c, x, y))
    }

    pub fn convert(&mut self, how: Convert, a: &Operand, to: Ty) -> Answer<Val> {
        let from = self.operand_ty(a);
        let v = self.value(a)?;
        let class = self.unit.class(to)?;
        let (Val::One(x), Class::One(l)) = (v, class) else {
            // The same bits: views, and pointers to trait objects.
            return Ok(match (v, class) {
                (Val::Two(p, _), Class::One(_)) => Val::One(p),
                _ => v,
            });
        };
        let (s, was, t) = (self.int_of(from), self.b.ty(x), l.ty);
        let signed = s.is_some_and(Int::signed);
        Ok(Val::One(match how {
            Convert::Int => {
                let v = self.resize(x, t, signed);
                match (&*self.kind(to), self.int_of(to)) {
                    (TyKind::Bool, _) => self.b.binary_with(Binary::And, v, 1),
                    (_, Some(i)) => self.wrap(v, i),
                    _ => v,
                }
            }
            Convert::Bits => self.same_bits(x, t),
            Convert::Float => match (was, t) {
                (Type::F32, Type::F64) => self.b.convert(lir::Convert::Promote, x, t),
                (Type::F64, Type::F32) => self.b.convert(lir::Convert::Demote, x, t),
                _ => x,
            },
            Convert::IntToFloat => self.b.convert(if signed { lir::Convert::FromSigned } else { lir::Convert::FromUnsigned }, x, t),
            Convert::FloatToInt => {
                let i = self.int_of(to).ok_or_else(|| self.unit.failed("a conversion that does not exist"))?;
                let v = self.b.convert(if i.signed() { lir::Convert::ToSigned } else { lir::Convert::ToUnsigned }, x, t);
                if i.bits() == t.bits() {
                    v
                } else if i.signed() {
                    let v = self.b.binary_with(Binary::MinSigned, v, i.max() as i128);
                    self.b.binary_with(Binary::MaxSigned, v, i.min())
                } else {
                    self.b.binary_with(Binary::MinUnsigned, v, i.max() as i128)
                }
            }
        }))
    }
    fn same_bits(&mut self, x: Value, to: Type) -> Value {
        let was = self.b.ty(x);
        if was == to {
            x
        } else if was.is_ptr() {
            let n = self.b.convert(lir::Convert::PtrToInt, x, Type::I64);
            self.same_bits(n, to)
        } else if to.is_ptr() {
            let n = self.same_bits(x, Type::I64);
            self.b.convert(lir::Convert::IntToPtr, n, to)
        } else {
            self.b.convert(lir::Convert::Bits, x, to)
        }
    }

    pub fn math(&mut self, op: Op, a: &Operand, to: Ty) -> Answer<Value> {
        let ty = self.operand_ty(a);
        let x = self.one(a)?;
        let t = self.b.ty(x);
        if t.is_float() {
            return Ok(match op {
                Op::Abs => self.b.unary(Unary::FloatAbs, x),
                Op::Sqrt => self.b.unary(Unary::Sqrt, x),
                Op::Floor => self.b.unary(Unary::Floor, x),
                Op::Ceil => self.b.unary(Unary::Ceil, x),
                Op::Trunc => self.b.unary(Unary::Truncate, x),
                Op::Round => {
                    // Halves go away from zero: one more than the whole part if the rest is that large.
                    let whole = self.b.unary(Unary::Truncate, x);
                    let rest = self.b.binary(Binary::FloatSub, x, whole);
                    let rest = self.b.unary(Unary::FloatAbs, rest);
                    let (half, one) = (self.b.float(t, 0.5), self.b.float(t, 1.0));
                    let up = self.b.float_compare(FloatCompare::GreaterEqual, rest, half);
                    let one = self.b.binary(Binary::CopySign, one, x);
                    let more = self.b.binary(Binary::FloatAdd, whole, one);
                    self.b.select(up, more, whole)
                }
                _ => return Err(self.unit.failed("this operation is not defined for floats")),
            });
        }
        let i = self.int_of(ty).ok_or_else(|| self.unit.failed("this operation is only defined for numbers"))?;
        let bits = self.extend(x, i.bits(), false);
        let v = match op {
            Op::CountOnes => self.b.unary(Unary::CountOnes, bits),
            Op::LeadingZeros => {
                let v = self.b.unary(Unary::LeadingZeros, bits);
                let unused = t.bits() - i.bits();
                if unused == 0 { v } else { self.b.binary_with(Binary::Sub, v, unused as i128) }
            }
            Op::TrailingZeros => {
                let v = self.b.unary(Unary::TrailingZeros, bits);
                if t.bits() == i.bits() { v } else { self.b.binary_with(Binary::MinUnsigned, v, i.bits() as i128) }
            }
            _ => return Err(self.unit.failed("this operation is only defined for floats")),
        };
        let Class::One(out) = self.unit.class(to)? else { return Err(self.unit.failed("a number was expected")) };
        Ok(self.resize(v, out.ty, false))
    }
}
