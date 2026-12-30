//! Makes functions, one instruction after another.

use crate::*;

/// Writes instructions at the end of the current block.
pub struct Builder {
    pub f: Function,
    pub at: Block,
    pub loc: Loc,
}

impl Builder {
    /// Starts the body of a function that is declared: its entry, with the parameters of its signature.
    pub fn new(declared: Function) -> Builder {
        let mut b = Builder { f: declared, at: Block(0), loc: Loc::default() };
        let entry = b.block();
        for i in 0..b.f.signature.params.len() {
            b.param(entry, b.f.signature.params[i].ty);
        }
        b
    }
    // ---- blocks ----

    pub fn block(&mut self) -> Block {
        self.f.blocks.push(BlockData { params: Vec::new(), insts: Vec::new(), end: End::Unreachable, at: Loc::default(), cold: false });
        Block(self.f.blocks.len() as u32 - 1)
    }
    /// A block that runs rarely.
    pub fn cold_block(&mut self) -> Block {
        let b = self.block();
        self.f.blocks[b.index()].cold = true;
        b
    }
    pub fn param(&mut self, b: Block, ty: Type) -> Value {
        let v = self.value(ty);
        self.f.blocks[b.index()].params.push(v);
        v
    }
    pub fn params(&self, b: Block) -> &[Value] {
        &self.f.blocks[b.index()].params
    }
    pub fn switch_to(&mut self, b: Block) {
        self.at = b;
    }
    /// Ends the current block.
    pub fn end(&mut self, end: End) {
        let b = &mut self.f.blocks[self.at.index()];
        b.end = end;
        b.at = self.loc;
    }
    pub fn jump(&mut self, to: impl Into<Target>) {
        self.end(End::Jump(to.into()));
    }
    pub fn branch(&mut self, cond: Value, yes: impl Into<Target>, no: impl Into<Target>, likely: Option<bool>) {
        self.end(End::Branch(cond, yes.into(), no.into(), likely));
    }
    pub fn slot(&mut self, size: u64, align: u64) -> Slot {
        self.f.slots.push(SlotData { size: size as u32, align: align as u32 });
        Slot(self.f.slots.len() as u32 - 1)
    }

    // ---- instructions ----

    fn value(&mut self, ty: Type) -> Value {
        self.f.values.push(ty);
        Value(self.f.values.len() as u32 - 1)
    }
    pub fn ty(&self, v: Value) -> Type {
        self.f.ty(v)
    }
    /// Adds an operation with results of these types.
    pub fn push(&mut self, op: Op, types: &[Type]) -> Vec<Value> {
        let results: Vec<Value> = types.iter().map(|t| self.value(*t)).collect();
        self.f.blocks[self.at.index()].insts.push(Inst { results: results.clone(), op, at: self.loc });
        results
    }
    fn one(&mut self, op: Op, ty: Type) -> Value {
        self.push(op, &[ty])[0]
    }

    /// A number, by its low bits.
    pub fn int(&mut self, ty: Type, v: u128) -> Value {
        let bits = ty.bits();
        self.one(Op::Int(ty, if bits >= 128 { v } else { v & ((1 << bits) - 1) }), ty)
    }
    pub fn size(&mut self, v: u64) -> Value {
        self.int(Type::I64, v as u128)
    }
    pub fn float(&mut self, ty: Type, v: f64) -> Value {
        self.one(Op::Float(ty, if ty == Type::F32 { (v as f32).to_bits() as u64 } else { v.to_bits() }), ty)
    }
    pub fn func(&mut self, f: Func) -> Value {
        self.one(Op::Func(f), PTR)
    }
    pub fn address(&mut self, a: impl Into<Address>) -> Value {
        match a.into() {
            Address { base: Base::Value(v), offset: 0 } => v,
            a => {
                let ty = if let Base::Value(v) = a.base { self.ty(v) } else { PTR };
                self.one(Op::Address(a), ty)
            }
        }
    }
    pub fn offset(&mut self, p: Value, n: Value, stride: u64) -> Value {
        let ty = self.ty(p);
        self.one(Op::Offset(p, n, stride as u32), ty)
    }
    pub fn unary(&mut self, op: Unary, a: Value) -> Value {
        let ty = self.ty(a);
        self.one(Op::Unary(op, a), ty)
    }
    pub fn binary(&mut self, op: Binary, a: Value, b: Value) -> Value {
        let ty = self.ty(a);
        self.one(Op::Binary(op, a, b), ty)
    }
    /// The same with a constant as the second operand.
    pub fn binary_with(&mut self, op: Binary, a: Value, b: i128) -> Value {
        let b = self.int(self.ty(a), b as u128);
        self.binary(op, a, b)
    }
    pub fn overflowing(&mut self, op: Overflowing, a: Value, b: Value) -> (Value, Value) {
        let ty = self.ty(a);
        let r = self.push(Op::Overflowing(op, a, b), &[ty, Type::I8]);
        (r[0], r[1])
    }
    pub fn compare(&mut self, op: Compare, a: Value, b: Value) -> Value {
        self.one(Op::Compare(op, a, b), Type::I8)
    }
    pub fn compare_with(&mut self, op: Compare, a: Value, b: i128) -> Value {
        let b = self.int(self.ty(a), b as u128);
        self.compare(op, a, b)
    }
    pub fn float_compare(&mut self, op: FloatCompare, a: Value, b: Value) -> Value {
        self.one(Op::FloatCompare(op, a, b), Type::I8)
    }
    pub fn select(&mut self, c: Value, a: Value, b: Value) -> Value {
        let ty = self.ty(a);
        self.one(Op::Select(c, a, b), ty)
    }
    pub fn convert(&mut self, how: Convert, a: Value, to: Type) -> Value {
        self.one(Op::Convert(how, a, to), to)
    }
    pub fn load(&mut self, ty: Type, a: impl Into<Address>, access: Access) -> Value {
        self.one(Op::Load(ty, a.into(), access), ty)
    }
    pub fn store(&mut self, v: Value, a: impl Into<Address>, access: Access) {
        self.push(Op::Store(v, a.into(), access), &[]);
    }
    pub fn call(&mut self, callee: Callee, args: Vec<Value>, results: &[Type]) -> Vec<Value> {
        self.push(Op::Call(callee, args), results)
    }
}
