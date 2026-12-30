//! Arithmetic, and what Cranelift leaves to others: division and products of 128 bits, remainders of
//! floats, and conversions that clamp.

use crate::function::Body;
use crate::object::Answer;
use opoka_lir::{Binary, Convert, Overflowing, Unary};
use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::{types, AbiParam, InstBuilder, Signature, Type, Value};

impl Body<'_, '_, '_> {
    fn type_of(&self, v: Value) -> Type {
        self.b.func.dfg.value_type(v)
    }
    /// A number of an integer type, by its bits.
    pub fn constant(&mut self, v: u128, t: Type) -> Value {
        if t == types::I128 {
            let (low, high) = (self.b.ins().iconst(types::I64, v as i64), self.b.ins().iconst(types::I64, (v >> 64) as i64));
            return self.b.ins().iconcat(low, high);
        }
        self.b.ins().iconst(t, v as i64)
    }

    /// Calls a function of the C library or of the C compiler's support library, which the library has itself for
    /// programs without a system. Numbers of 128 bits travel in two registers.
    pub fn support(&mut self, name: &str, args: &[Value], ret: Type) -> Answer<Value> {
        let mut s = Signature::new(self.unit.c());
        let mut list = Vec::new();
        for &a in args {
            let t = self.type_of(a);
            if t == types::I128 {
                let (low, high) = self.b.ins().isplit(a);
                s.params.extend([AbiParam::new(types::I64), AbiParam::new(types::I64)]);
                list.extend([low, high]);
            } else {
                s.params.push(AbiParam::new(t));
                list.push(a);
            }
        }
        if ret == types::I128 {
            s.returns.extend([AbiParam::new(types::I64), AbiParam::new(types::I64)]);
        } else {
            s.returns.push(AbiParam::new(ret));
        }
        let f = self.unit.support(name, &s)?;
        let f = self.function(f);
        let call = self.b.ins().call(f, &list);
        let r = self.b.inst_results(call).to_vec();
        Ok(if ret == types::I128 { self.b.ins().iconcat(r[0], r[1]) } else { r[0] })
    }

    pub fn unary(&mut self, k: Unary, x: Value) -> Value {
        match k {
            Unary::Neg => self.b.ins().ineg(x),
            Unary::Not => self.b.ins().bnot(x),
            Unary::CountOnes if self.unit.lir.target.kernel => self.count_ones(x),
            Unary::CountOnes => self.b.ins().popcnt(x),
            Unary::LeadingZeros => self.b.ins().clz(x),
            Unary::TrailingZeros => self.b.ins().ctz(x),
            Unary::SwapBytes if self.type_of(x) == types::I8 => x,
            Unary::SwapBytes => self.b.ins().bswap(x),
            Unary::ReverseBits => self.b.ins().bitrev(x),
            Unary::FloatNeg => self.b.ins().fneg(x),
            Unary::FloatAbs => self.b.ins().fabs(x),
            Unary::Sqrt => self.b.ins().sqrt(x),
            Unary::Floor => self.b.ins().floor(x),
            Unary::Ceil => self.b.ins().ceil(x),
            Unary::Truncate => self.b.ins().trunc(x),
            Unary::Nearest => self.b.ins().nearest(x),
        }
    }

    /// How many bits are 1: first in each pair of bits, then in 4, in 8, and in all of them. On ARM, Cranelift has
    /// instructions for vectors in its way of doing that, and code for a kernel cannot use those.
    fn count_ones(&mut self, x: Value) -> Value {
        let t = self.type_of(x);
        if t == types::I128 {
            let (low, high) = self.b.ins().isplit(x);
            let (low, high) = (self.count_ones(low), self.count_ones(high));
            let (sum, zero) = (self.b.ins().iadd(low, high), self.b.ins().iconst(types::I64, 0));
            return self.b.ins().iconcat(sum, zero);
        }
        let x = if t == types::I64 { x } else { self.b.ins().uextend(types::I64, x) };
        let every = |bytes: u64| (bytes * 0x0101_0101_0101_0101) as i64;
        let odd = self.b.ins().ushr_imm_u(x, 1);
        let odd = self.b.ins().band_imm_s(odd, every(0x55));
        let x = self.b.ins().isub(x, odd);
        let (next, even) = (self.b.ins().ushr_imm_u(x, 2), self.b.ins().band_imm_s(x, every(0x33)));
        let next = self.b.ins().band_imm_s(next, every(0x33));
        let x = self.b.ins().iadd(even, next);
        let next = self.b.ins().ushr_imm_u(x, 4);
        let x = self.b.ins().iadd(x, next);
        let x = self.b.ins().band_imm_s(x, every(0x0f));
        let x = self.b.ins().imul_imm_s(x, every(1));
        let x = self.b.ins().ushr_imm_u(x, 56);
        if t == types::I64 { x } else { self.b.ins().ireduce(t, x) }
    }

    pub fn binary(&mut self, k: Binary, x: Value, y: Value) -> Answer<Value> {
        let t = self.type_of(x);
        let wide = t == types::I128;
        Ok(match k {
            Binary::Add => self.b.ins().iadd(x, y),
            Binary::Sub => self.b.ins().isub(x, y),
            Binary::Mul if t == types::I8X16 => self.multiply_bytes(x, y),
            Binary::Mul => self.b.ins().imul(x, y),
            Binary::DivSigned if wide => self.support("__divti3", &[x, y], t)?,
            Binary::DivUnsigned if wide => self.support("__udivti3", &[x, y], t)?,
            Binary::RemSigned if wide => self.support("__modti3", &[x, y], t)?,
            Binary::RemUnsigned if wide => self.support("__umodti3", &[x, y], t)?,
            Binary::DivSigned => self.b.ins().sdiv(x, y),
            Binary::DivUnsigned => self.b.ins().udiv(x, y),
            Binary::RemSigned => self.b.ins().srem(x, y),
            Binary::RemUnsigned => self.b.ins().urem(x, y),
            Binary::And => self.b.ins().band(x, y),
            Binary::Or => self.b.ins().bor(x, y),
            Binary::Xor => self.b.ins().bxor(x, y),
            Binary::Shl => self.b.ins().ishl(x, y),
            Binary::ShrSigned => self.b.ins().sshr(x, y),
            Binary::ShrUnsigned => self.b.ins().ushr(x, y),
            Binary::MinSigned => self.b.ins().smin(x, y),
            Binary::MinUnsigned => self.b.ins().umin(x, y),
            Binary::MaxSigned => self.b.ins().smax(x, y),
            Binary::MaxUnsigned => self.b.ins().umax(x, y),
            Binary::FloatAdd => self.b.ins().fadd(x, y),
            Binary::FloatSub => self.b.ins().fsub(x, y),
            Binary::FloatMul => self.b.ins().fmul(x, y),
            Binary::FloatDiv => self.b.ins().fdiv(x, y),
            Binary::FloatRem => self.support(if t == types::F32 { "fmodf" } else { "fmod" }, &[x, y], t)?,
            Binary::CopySign => self.b.ins().fcopysign(x, y),
        })
    }

    /// The products of 16 bytes, by way of 8 numbers of two bytes: those in the lower bytes, and then
    /// those in the upper ones.
    fn multiply_bytes(&mut self, x: Value, y: Value) -> Value {
        let (x, y) = (self.bits(x, types::I16X8), self.bits(y, types::I16X8));
        let low = self.b.ins().imul(x, y);
        let ones = self.b.ins().iconst(types::I16, 0xff);
        let ones = self.b.ins().splat(types::I16X8, ones);
        let low = self.b.ins().band(low, ones);
        let (x, y) = (self.b.ins().ushr_imm_u(x, 8), self.b.ins().ushr_imm_u(y, 8));
        let high = self.b.ins().imul(x, y);
        let high = self.b.ins().ishl_imm_u(high, 8);
        let v = self.b.ins().bor(low, high);
        self.bits(v, types::I8X16)
    }

    pub fn overflowing(&mut self, k: Overflowing, x: Value, y: Value) -> Answer<(Value, Value)> {
        let wide = self.type_of(x) == types::I128;
        Ok(match k {
            Overflowing::AddSigned => self.b.ins().sadd_overflow(x, y),
            Overflowing::AddUnsigned => self.b.ins().uadd_overflow(x, y),
            Overflowing::SubSigned => self.b.ins().ssub_overflow(x, y),
            Overflowing::SubUnsigned => self.b.ins().usub_overflow(x, y),
            Overflowing::MulSigned | Overflowing::MulUnsigned if wide => {
                let v = self.b.ins().imul(x, y);
                (v, self.wide_overflow(x, y, v, k == Overflowing::MulSigned)?)
            }
            Overflowing::MulSigned => self.b.ins().smul_overflow(x, y),
            Overflowing::MulUnsigned => self.b.ins().umul_overflow(x, y),
        })
    }
    /// Whether a product of 128 bits is not the exact one: dividing it does not lead back.
    fn wide_overflow(&mut self, a: Value, b: Value, v: Value, signed: bool) -> Answer<Value> {
        let (check, done) = (self.b.create_block(), self.b.create_block());
        self.b.append_block_param(done, types::I8);
        let zero = self.b.ins().iconst(types::I8, 0);
        let some = self.b.ins().icmp_imm_s(IntCC::NotEqual, a, 0);
        self.b.ins().brif(some, check, &[], done, &[zero.into()]);
        self.b.switch_to_block(check);
        let back = self.binary(if signed { Binary::DivSigned } else { Binary::DivUnsigned }, v, a)?;
        let mut wrong = self.b.ins().icmp(IntCC::NotEqual, back, b);
        if signed {
            // `-1 * MIN` wraps around to `MIN`, which leads back.
            let minus = self.b.ins().icmp_imm_s(IntCC::Equal, a, -1);
            let least = self.constant(1 << 127, types::I128);
            let least = self.b.ins().icmp(IntCC::Equal, b, least);
            let both = self.b.ins().band(minus, least);
            wrong = self.b.ins().bor(wrong, both);
        }
        self.b.ins().jump(done, &[wrong.into()]);
        self.b.switch_to_block(done);
        Ok(self.b.block_params(done)[0])
    }

    pub fn convert(&mut self, k: Convert, x: Value, t: Type) -> Answer<Value> {
        let was = self.type_of(x);
        Ok(match k {
            Convert::Reduce => self.b.ins().ireduce(t, x),
            Convert::ExtendSigned => self.b.ins().sextend(t, x),
            Convert::ExtendUnsigned => self.b.ins().uextend(t, x),
            Convert::Promote => self.b.ins().fpromote(t, x),
            Convert::Demote => self.b.ins().fdemote(t, x),
            Convert::FromSigned | Convert::FromUnsigned if was == types::I128 => {
                let name = match (k == Convert::FromSigned, t) {
                    (true, types::F32) => "__floattisf",
                    (true, _) => "__floattidf",
                    (false, types::F32) => "__floatuntisf",
                    (false, _) => "__floatuntidf",
                };
                self.support(name, &[x], t)?
            }
            Convert::FromSigned => {
                let x = if was == types::I64 { x } else { self.b.ins().sextend(types::I64, x) };
                self.b.ins().fcvt_from_sint(t, x)
            }
            Convert::FromUnsigned => {
                let x = if was == types::I64 { x } else { self.b.ins().uextend(types::I64, x) };
                self.b.ins().fcvt_from_uint(t, x)
            }
            Convert::ToSigned => self.clamp(x, t, true)?,
            Convert::ToUnsigned => self.clamp(x, t, false)?,
            Convert::Bits => self.bits(x, t),
            // Addresses are numbers here, and there is one address space.
            Convert::PtrToInt | Convert::IntToPtr | Convert::Space => x,
        })
    }

    /// The part of a float before the point, clamped to the type; NaN is 0.
    fn clamp(&mut self, x: Value, t: Type, signed: bool) -> Answer<Value> {
        let whole = |f: &mut Self, t: Type| if signed { f.b.ins().fcvt_to_sint_sat(t, x) } else { f.b.ins().fcvt_to_uint_sat(t, x) };
        if t == types::I32 || t == types::I64 {
            return Ok(whole(self, t));
        }
        let bits = t.bits();
        if t != types::I128 {
            let v = whole(self, types::I32);
            let v = if signed {
                let (most, least) = (self.b.ins().iconst(types::I32, (1 << (bits - 1)) - 1), self.b.ins().iconst(types::I32, (-1i64 << (bits - 1)) & 0xffff_ffff));
                let v = self.b.ins().smin(v, most);
                self.b.ins().smax(v, least)
            } else {
                let most = self.b.ins().iconst(types::I32, (1 << bits) - 1);
                self.b.ins().umin(v, most)
            };
            return Ok(self.b.ins().ireduce(t, v));
        }
        let double = if self.type_of(x) == types::F32 { self.b.ins().fpromote(types::F64, x) } else { x };
        let raw = self.support(if signed { "__fixdfti" } else { "__fixunsdfti" }, &[double], t)?;
        // Outside the range of 128 bits, that function says nothing useful.
        let high = 2f64.powi(128 - signed as i32);
        let (top, bottom) = (self.b.ins().f64const(high), self.b.ins().f64const(if signed { -high } else { 0.0 }));
        let (most, least) = if signed { (i128::MAX as u128, i128::MIN as u128) } else { (u128::MAX, 0) };
        let (most, least, zero) = (self.constant(most, t), self.constant(least, t), self.constant(0, t));
        let above = self.b.ins().fcmp(FloatCC::GreaterThanOrEqual, double, top);
        let below = self.b.ins().fcmp(FloatCC::LessThanOrEqual, double, bottom);
        let v = self.b.ins().select(above, most, raw);
        let v = self.b.ins().select(below, least, v);
        let nan = self.b.ins().fcmp(FloatCC::NotEqual, double, double);
        Ok(self.b.ins().select(nan, zero, v))
    }
}
