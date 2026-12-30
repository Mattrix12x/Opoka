//! One function as Cranelift's intermediate code. Values stay values and blocks stay blocks, so this is
//! a translation instruction by instruction.

use crate::object::{Answer, Unit};
use opoka_lir as lir;
use opoka_lir::dominance::Dominance;
use opoka_lir::{Access, Address, Base, Callee, End, Inst, Loc, Op, Type, Update};
use opoka_target::Arch;
use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::{types, AbiParam, AtomicRmwOp, BlockArg, Endianness, FuncRef, GlobalValue, GlobalValueData, InstBuilder, MemFlagsData, SourceLoc, StackSlot, StackSlotData, StackSlotKind, TrapCode, Value};
use cranelift_codegen::Context;
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Switch};
use cranelift_module::Module;
use rustc_hash::FxHashMap as HashMap;

/// Where a slot is.
#[derive(Clone, Copy)]
enum Space {
    Slot(StackSlot),
    /// Cranelift aligns slots to 16 bytes at most. Others are aligned when the function starts.
    Aligned(Value),
}

pub(crate) struct Body<'x, 'f, 'm> {
    pub unit: &'x mut Unit<'m>,
    pub b: FunctionBuilder<'f>,
    f: &'x lir::Function,
    values: Vec<Option<Value>>,
    blocks: Vec<cranelift_codegen::ir::Block>,
    slots: Vec<Space>,
    functions: HashMap<cranelift_module::FuncId, FuncRef>,
    data: HashMap<lir::DataId, GlobalValue>,
    /// The places that instructions come from. Cranelift knows them by their position here, so that the
    /// code of a function stays the same when the function moves in its file.
    places: Vec<Loc>,
    numbers: HashMap<Loc, u32>,
}

/// Translates a function into `context`. Returns the places that its source locations stand for.
pub(crate) fn define(unit: &mut Unit, context: &mut Context, frontend: &mut FunctionBuilderContext, f: &lir::Function) -> Answer<Vec<Loc>> {
    context.clear();
    context.func.signature = unit.signature(&f.signature)?;
    let b = FunctionBuilder::new(&mut context.func, frontend);
    let mut x = Body { unit, b, f, values: vec![None; f.values.len()], blocks: Vec::new(), slots: Vec::new(), functions: HashMap::default(), data: HashMap::default(), places: Vec::new(), numbers: HashMap::default() };
    x.whole()?;
    x.b.seal_all_blocks();
    let config = x.unit.module.target_config();
    x.b.finalize(config);
    Ok(x.places)
}

/// How memory is accessed.
fn flags(a: &Access, size: u32) -> MemFlagsData {
    // Accesses never trap by themselves: that a pointer is valid is the program's business.
    MemFlagsData::new().with_notrap().with_aligned(a.align >= size).with_volatile(a.volatile).with_readonly(a.constant && !a.volatile)
}

impl Body<'_, '_, '_> {
    fn whole(&mut self) -> Answer<()> {
        // A definition comes before its uses in this order.
        let order = Dominance::new(self.f).order;
        self.blocks = self.f.blocks.iter().map(|_| self.b.create_block()).collect();
        for &b in &order {
            let (from, to) = (&self.f.blocks[b.index()], self.blocks[b.index()]);
            for &p in &from.params {
                let t = self.unit.ty(self.f.ty(p))?;
                self.values[p.index()] = Some(self.b.append_block_param(to, t));
            }
            // Cranelift wants the first block to be a usual one.
            if from.cold && b.index() != 0 {
                self.b.set_cold_block(to);
            }
        }
        for (i, &b) in order.iter().enumerate() {
            let block = &self.f.blocks[b.index()];
            self.b.switch_to_block(self.blocks[b.index()]);
            if i == 0 {
                for s in &self.f.slots {
                    let space = self.space(s.size, s.align);
                    self.slots.push(space);
                }
            }
            for inst in &block.insts {
                self.at(inst.at);
                self.inst(inst)?;
            }
            self.at(block.at);
            self.end(&block.end)?;
        }
        if self.unit.lir.target.aligns() {
            // Behind the slots, Cranelift keeps registers of 16 bytes that it needs for something else meanwhile.
            let end = self.b.func.sized_stack_slots.values().fold(0, |end: u32, s| end.next_multiple_of(8 << s.align_shift.saturating_sub(3)) + s.size);
            if end.next_multiple_of(8) % 16 != 0 {
                self.b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 8, 3));
            }
        }
        Ok(())
    }

    fn space(&mut self, size: u32, align: u32) -> Space {
        let extra = if align > 16 { align } else { 0 };
        let slot = self.b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, (size + extra).max(1), align.min(16).trailing_zeros() as u8));
        if extra == 0 {
            return Space::Slot(slot);
        }
        let at = self.b.ins().stack_addr(types::I64, slot, 0);
        let up = self.b.ins().iadd_imm_s(at, align as i64 - 1);
        Space::Aligned(self.b.ins().band_imm_s(up, -(align as i64)))
    }

    fn at(&mut self, l: Loc) {
        let place = if l.line == 0 {
            SourceLoc::default()
        } else {
            let places = &mut self.places;
            SourceLoc::new(*self.numbers.entry(l).or_insert_with(|| {
                places.push(l);
                places.len() as u32 - 1
            }))
        };
        self.b.set_srcloc(place);
    }

    // ---- operands ----

    fn value(&self, v: lir::Value) -> Value {
        of(&self.values, v)
    }
    /// A base and an offset that instructions can take.
    fn address(&mut self, a: &Address) -> (Value, i32) {
        let base = match a.base {
            Base::Value(v) => self.value(v),
            Base::Slot(s) => match self.slots[s.index()] {
                Space::Slot(s) => self.b.ins().stack_addr(types::I64, s, 0),
                Space::Aligned(v) => v,
            },
            Base::Data(d) => {
                let near = !self.unit.lir.target.hosted();
                // A program that loads this one as a library can have the only copy of what it exports.
                let shared = !near && self.unit.lir.data[d.index()].linkage.is_exported();
                let (module, b, id) = (&mut self.unit.module, &mut self.b, self.unit.data[d.index()]);
                let g = *self.data.entry(d).or_insert_with(|| {
                    let g = module.declare_data_in_func(id, b.func);
                    if let GlobalValueData::Symbol { colocated, .. } = &mut b.func.global_values[g] {
                        *colocated = near || *colocated && !shared;
                    }
                    g
                });
                self.b.ins().symbol_value(types::I64, g)
            }
        };
        (base, a.offset)
    }
    fn whole_address(&mut self, a: &Address) -> Value {
        match self.address(a) {
            (v, 0) => v,
            (v, o) => self.b.ins().iadd_imm_s(v, o as i64),
        }
    }
    pub fn function(&mut self, id: cranelift_module::FuncId) -> FuncRef {
        let near = self.unit.is_near(id);
        let (module, b) = (&mut self.unit.module, &mut self.b);
        *self.functions.entry(id).or_insert_with(|| {
            let f = module.declare_func_in_func(id, b.func);
            b.func.dfg.ext_funcs[f].colocated |= near;
            f
        })
    }

    // ---- instructions ----

    fn inst(&mut self, i: &Inst) -> Answer<()> {
        let ty = |v: &lir::Value| self.f.ty(*v);
        let one = match &i.op {
            Op::Int(t, v) => {
                let t = self.unit.ty(*t)?;
                self.constant(*v, t)
            }
            Op::Float(Type::F32, v) => self.b.ins().f32const(f32::from_bits(*v as u32)),
            Op::Float(_, v) => self.b.ins().f64const(f64::from_bits(*v)),
            Op::Func(f) => {
                let f = self.function(self.unit.functions[f.index()]);
                self.b.ins().func_addr(types::I64, f)
            }
            Op::Address(a) => self.whole_address(a),
            Op::Offset(p, n, stride) => {
                let (p, n) = (self.value(*p), self.value(*n));
                let by = if *stride == 1 { n } else { self.b.ins().imul_imm_s(n, *stride as i64) };
                self.b.ins().iadd(p, by)
            }
            Op::Unary(k, a) => self.unary(*k, self.value(*a)),
            Op::Binary(k, a, b) => self.binary(*k, self.value(*a), self.value(*b))?,
            Op::Overflowing(k, a, b) => {
                let (v, over) = self.overflowing(*k, self.value(*a), self.value(*b))?;
                self.values[i.results[0].index()] = Some(v);
                self.values[i.results[1].index()] = Some(over);
                return Ok(());
            }
            Op::Compare(k, a, b) => {
                let cc = condition(*k);
                self.b.ins().icmp(cc, of(&self.values, *a), of(&self.values, *b))
            }
            Op::FloatCompare(k, a, b) => {
                let cc = match k {
                    lir::FloatCompare::Equal => FloatCC::Equal,
                    lir::FloatCompare::NotEqual => FloatCC::NotEqual,
                    lir::FloatCompare::Less => FloatCC::LessThan,
                    lir::FloatCompare::LessEqual => FloatCC::LessThanOrEqual,
                    lir::FloatCompare::Greater => FloatCC::GreaterThan,
                    lir::FloatCompare::GreaterEqual => FloatCC::GreaterThanOrEqual,
                };
                self.b.ins().fcmp(cc, of(&self.values, *a), of(&self.values, *b))
            }
            Op::Select(c, a, b) => self.b.ins().select(of(&self.values, *c), of(&self.values, *a), of(&self.values, *b)),
            Op::Convert(k, a, to) => {
                let t = self.unit.ty(*to)?;
                self.convert(*k, self.value(*a), t)?
            }
            Op::Load(t, a, how) => {
                let t = self.unit.ty(*t)?;
                let (a, o) = self.address(a);
                if self.is_loose(t, how) { self.load_parts(t, how, a, o) } else { self.b.ins().load(t, flags(how, t.bytes()), a, o) }
            }
            Op::Store(v, a, how) => {
                let v = self.value(*v);
                let size = self.b.func.dfg.value_type(v).bytes();
                let (a, o) = self.address(a);
                if self.is_loose(self.b.func.dfg.value_type(v), how) {
                    self.store_parts(v, how, a, o);
                } else {
                    self.b.ins().store(flags(how, size), v, a, o);
                }
                return Ok(());
            }
            Op::Copy { to, from, bytes, overlap, .. } => {
                let (to, from, bytes) = (self.value(*to), self.value(*from), self.value(*bytes));
                let config = self.unit.module.target_config();
                if !self.unit.lir.target.hosted() {
                    self.support(if *overlap { "memmove" } else { "memcpy" }, &[to, from, bytes], types::I64)?;
                } else if *overlap {
                    self.b.call_memmove(config, to, from, bytes);
                } else {
                    self.b.call_memcpy(config, to, from, bytes);
                }
                return Ok(());
            }
            Op::Fill { to, byte, bytes, .. } => {
                let (to, byte, bytes) = (self.value(*to), self.value(*byte), self.value(*bytes));
                let config = self.unit.module.target_config();
                if self.unit.lir.target.hosted() {
                    self.b.call_memset(config, to, byte, bytes);
                } else {
                    let byte = self.b.ins().uextend(types::I32, byte);
                    self.support("memset", &[to, byte, bytes], types::I64)?;
                }
                return Ok(());
            }
            // Cranelift has only the strongest order, which is right for every other one.
            Op::AtomicLoad(t, a, _) => {
                let t = self.unit.ty(*t)?;
                let a = self.whole_address(a);
                self.b.ins().atomic_load(t, ATOMIC, a)
            }
            Op::AtomicStore(v, a, _) => {
                let a = self.whole_address(a);
                self.b.ins().atomic_store(ATOMIC, of(&self.values, *v), a);
                return Ok(());
            }
            Op::AtomicUpdate(k, a, v, _) => {
                let op = match k {
                    Update::Swap => AtomicRmwOp::Xchg,
                    Update::Add => AtomicRmwOp::Add,
                    Update::Sub => AtomicRmwOp::Sub,
                    Update::And => AtomicRmwOp::And,
                    Update::Or => AtomicRmwOp::Or,
                    Update::Xor => AtomicRmwOp::Xor,
                    Update::MinSigned => AtomicRmwOp::Smin,
                    Update::MinUnsigned => AtomicRmwOp::Umin,
                    Update::MaxSigned => AtomicRmwOp::Smax,
                    Update::MaxUnsigned => AtomicRmwOp::Umax,
                };
                let t = self.unit.ty(ty(v))?;
                let a = self.whole_address(a);
                self.b.ins().atomic_rmw(t, ATOMIC, op, a, of(&self.values, *v))
            }
            Op::AtomicExchange(a, v, w, _, _) => {
                let a = self.whole_address(a);
                self.b.ins().atomic_cas(ATOMIC, a, of(&self.values, *v), of(&self.values, *w))
            }
            Op::Fence(_, signal) => {
                if *signal {
                    self.b.ins().sequence_point();
                } else {
                    self.b.ins().fence();
                }
                return Ok(());
            }
            // Cranelift has no such hint, and nothing depends on it.
            Op::Pause => return Ok(()),
            Op::Call(callee, args) => {
                let mut args: Vec<Value> = args.iter().map(|a| self.value(*a)).collect();
                let call = match callee {
                    Callee::Pointer(p, s) if s.named.is_some() && self.unit.lir.target.arch == Arch::X86_64 => {
                        let through = self.unit.variadic(s)?;
                        let through = self.function(through);
                        let mut s = self.unit.signature(s)?;
                        s.params.push(AbiParam::new(types::I64));
                        let s = self.b.import_signature(s);
                        args.push(of(&self.values, *p));
                        let through = self.b.ins().func_addr(types::I64, through);
                        self.b.ins().call_indirect(s, through, &args)
                    }
                    Callee::Known(f) => {
                        let f = self.function(self.unit.functions[f.index()]);
                        self.b.ins().call(f, &args)
                    }
                    Callee::Pointer(p, s) => {
                        let s = self.unit.signature(s)?;
                        let s = self.b.import_signature(s);
                        self.b.ins().call_indirect(s, of(&self.values, *p), &args)
                    }
                };
                for (r, v) in i.results.iter().zip(self.b.inst_results(call)) {
                    self.values[r.index()] = Some(*v);
                }
                return Ok(());
            }
            Op::Splat(a, n) => {
                let t = self.unit.ty(Type::Vector(lir::lane_of(ty(a)).expect("a lane"), *n))?;
                self.b.ins().splat(t, of(&self.values, *a))
            }
            Op::Lane(a, n) => self.b.ins().extractlane(of(&self.values, *a), *n),
            Op::WithLane(a, n, x) => self.b.ins().insertlane(of(&self.values, *a), of(&self.values, *x), *n),
            // Lane by lane: for bytes in any order, Cranelift calls a function that only its own
            // runtime has, unless the processor is known to have an instruction for it.
            Op::Shuffle(a, b, lanes) => {
                let to = self.unit.ty(self.f.ty(i.results[0]))?;
                let count = self.b.func.dfg.value_type(self.value(*a)).lane_count() as u8;
                let first = self.b.ins().extractlane(of(&self.values, if lanes[0] < count { *a } else { *b }), lanes[0] % count);
                let mut v = self.b.ins().splat(to, first);
                for (k, lane) in lanes.iter().enumerate().skip(1).filter(|l| *l.1 != lanes[0]) {
                    let x = self.b.ins().extractlane(of(&self.values, if *lane < count { *a } else { *b }), lane % count);
                    v = self.b.ins().insertlane(v, x, k as u8);
                }
                v
            }
            Op::Asm(asm) => {
                // Cranelift cannot place foreign instructions, so a function of its own runs them.
                let types: Vec<Option<Type>> = asm.operands.iter().map(|o| o.input.as_ref().map(ty).or(o.output)).collect();
                let id = self.unit.block(asm, &types, self.f, i.at)?;
                let f = self.function(id);
                let slot = self.b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, opoka_asm::STRIDE * asm.operands.len().max(1) as u32, 4));
                let at = |k: usize| (k as u32 * opoka_asm::STRIDE) as i32;
                let base = self.b.ins().stack_addr(types::I64, slot, 0);
                for (k, v) in asm.operands.iter().enumerate().filter_map(|(k, o)| Some((k, o.input?))) {
                    self.b.ins().store(MemFlagsData::new().with_notrap(), of(&self.values, v), base, at(k));
                }
                self.b.ins().call(f, &[base]);
                let results = asm.operands.iter().enumerate().filter_map(|(k, o)| Some((k, o.output?)));
                for (r, (k, t)) in i.results.iter().zip(results) {
                    let t = self.unit.ty(t)?;
                    self.values[r.index()] = Some(self.b.ins().load(t, MemFlagsData::new().with_notrap(), base, at(k)));
                }
                return Ok(());
            }
        };
        self.values[i.results[0].index()] = Some(one);
        Ok(())
    }

    /// Whether an access is not aligned enough for a processor that asks for it. Numbers of 128 bits are read and
    /// written as two halves in any case.
    fn is_loose(&self, t: cranelift_codegen::ir::Type, how: &Access) -> bool {
        self.unit.lir.target.aligns() && how.align < if t == types::I128 { 8 } else { t.bytes() }
    }
    /// The integer of so many bytes, or that of 8 if there are more.
    fn part(bytes: u32) -> cranelift_codegen::ir::Type {
        match bytes { 1 => types::I8, 2 => types::I16, 4 => types::I32, _ => types::I64 }
    }
    /// The integers of up to 64 bits that a value consists of, from the lowest on.
    fn words(&mut self, v: Value) -> Vec<Value> {
        let t = self.b.func.dfg.value_type(v);
        if t.bytes() < 16 {
            return vec![self.bits(v, Self::part(t.bytes()))];
        }
        let v = self.bits(v, types::I128);
        let (low, high) = self.b.ins().isplit(v);
        vec![low, high]
    }
    fn load_parts(&mut self, t: cranelift_codegen::ir::Type, how: &Access, at: Value, offset: i32) -> Value {
        let part = Self::part(how.align);
        let word = Self::part(t.bytes());
        let words: Vec<Value> = (0..t.bytes() / word.bytes()).map(|w| {
            let mut all = None;
            for k in 0..word.bytes() / part.bytes() {
                let v = self.b.ins().load(part, flags(how, part.bytes()), at, offset + (w * word.bytes() + k * part.bytes()) as i32);
                let v = if part == word { v } else { self.b.ins().uextend(word, v) };
                let v = self.b.ins().ishl_imm_u(v, (k * part.bits()) as i64);
                all = Some(match all { Some(a) => self.b.ins().bor(a, v), None => v });
            }
            all.expect("a word has a part")
        }).collect();
        match words[..] {
            [one] => self.bits(one, t),
            _ => {
                let v = self.b.ins().iconcat(words[0], words[1]);
                self.bits(v, t)
            }
        }
    }
    fn store_parts(&mut self, v: Value, how: &Access, at: Value, offset: i32) {
        let part = Self::part(how.align);
        for (w, word) in self.words(v).into_iter().enumerate() {
            let t = self.b.func.dfg.value_type(word);
            for k in 0..t.bytes() / part.bytes() {
                let x = self.b.ins().ushr_imm_u(word, (k * part.bits()) as i64);
                let x = if part == t { x } else { self.b.ins().ireduce(part, x) };
                self.b.ins().store(flags(how, part.bytes()), x, at, offset + (w as u32 * t.bytes() + k * part.bytes()) as i32);
            }
        }
    }

    /// The same bits as another type.
    pub fn bits(&mut self, v: Value, to: cranelift_codegen::ir::Type) -> Value {
        if self.b.func.dfg.value_type(v) == to { v } else { self.b.ins().bitcast(to, MemFlagsData::new().with_endianness(Endianness::Little), v) }
    }

    // ---- the ends of blocks ----

    fn args(&self, t: &lir::Target) -> Vec<BlockArg> {
        t.args.iter().map(|a| BlockArg::Value(self.value(*a))).collect()
    }

    fn end(&mut self, e: &End) -> Answer<()> {
        match e {
            End::Jump(t) => {
                let args = self.args(t);
                self.b.ins().jump(self.blocks[t.block.index()], &args);
            }
            End::Branch(c, yes, no, _) => {
                let (c, a, b) = (self.value(*c), self.args(yes), self.args(no));
                self.b.ins().brif(c, self.blocks[yes.block.index()], &a, self.blocks[no.block.index()], &b);
            }
            End::Switch(v, cases, other) => self.switch(self.value(*v), cases, other),
            End::Return(values) => {
                let values: Vec<Value> = values.iter().map(|v| self.value(*v)).collect();
                self.b.ins().return_(&values);
            }
            End::Trap => {
                self.b.ins().trap(TrapCode::unwrap_user(1));
            }
            End::Unreachable => {
                self.b.ins().trap(TrapCode::unwrap_user(2));
            }
        }
        Ok(())
    }

    fn switch(&mut self, v: Value, cases: &[(u128, lir::Target)], other: &lir::Target) {
        let t = self.b.func.dfg.value_type(v);
        if cases.len() < 4 || t == types::I128 {
            for (case, to) in cases {
                let same = if *case <= i32::MAX as u128 {
                    self.b.ins().icmp_imm_s(IntCC::Equal, v, *case as i64)
                } else {
                    let c = self.constant(*case, t);
                    self.b.ins().icmp(IntCC::Equal, v, c)
                };
                let next = self.b.create_block();
                let args = self.args(to);
                self.b.ins().brif(same, self.blocks[to.block.index()], &args, next, &[]);
                self.b.switch_to_block(next);
            }
            let args = self.args(other);
            self.b.ins().jump(self.blocks[other.block.index()], &args);
            return;
        }
        // The table leads to blocks without parameters; others are entered through one of these.
        let mut ways = Vec::new();
        let mut way = |x: &mut Self, to: &lir::Target| {
            if to.args.is_empty() {
                return x.blocks[to.block.index()];
            }
            let b = x.b.create_block();
            ways.push((b, to.clone()));
            b
        };
        let mut s = Switch::new();
        for (case, to) in cases {
            s.set_entry(*case, way(self, to));
        }
        let other = way(self, other);
        s.emit(&mut self.b, v, other);
        for (b, to) in ways {
            self.b.switch_to_block(b);
            let args = self.args(&to);
            self.b.ins().jump(self.blocks[to.block.index()], &args);
        }
    }
}

/// What stands for a value.
fn of(values: &[Option<Value>], v: lir::Value) -> Value {
    values[v.index()].expect("a definition comes before its uses")
}

const ATOMIC: MemFlagsData = MemFlagsData::new().with_notrap().with_aligned(true);

fn condition(k: lir::Compare) -> IntCC {
    use lir::Compare as C;
    match k {
        C::Equal => IntCC::Equal,
        C::NotEqual => IntCC::NotEqual,
        C::LessSigned => IntCC::SignedLessThan,
        C::LessEqualSigned => IntCC::SignedLessThanOrEqual,
        C::GreaterSigned => IntCC::SignedGreaterThan,
        C::GreaterEqualSigned => IntCC::SignedGreaterThanOrEqual,
        C::LessUnsigned => IntCC::UnsignedLessThan,
        C::LessEqualUnsigned => IntCC::UnsignedLessThanOrEqual,
        C::GreaterUnsigned => IntCC::UnsignedGreaterThan,
        C::GreaterEqualUnsigned => IntCC::UnsignedGreaterThanOrEqual,
    }
}
