//! LIR, the low-level representation: functions in SSA form with block arguments, machine types, and
//! memory that is read and written explicitly. [`text`] writes it as text and reads it back,
//! [`verify()`] says whether it is valid, and [`promote`] turns what is kept in the stack frame into
//! values. Nothing here knows Opoka. What Opoka's types guarantee arrives as facts about parameters,
//! results and loads, which an optimiser may rely on.
//!
//! `docs/IR.md` defines what each operation does.

mod build;
pub mod dominance;
pub mod effects;
pub mod facts;
pub mod fold;
pub mod lex;
pub mod names;
pub mod promote;
pub mod run;
pub mod text;
pub mod verify;

pub use build::Builder;
pub use promote::promote;
pub use lex::ParseError;
pub use text::{parse, parse_with_places, Places};
pub use verify::{verify, verify_function, Invalid};

use opoka_target::Features;

macro_rules! ids {
    ($($(#[$doc:meta])* $name:ident),*) => {$(
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
        pub struct $name(pub u32);
        impl $name {
            pub fn index(self) -> usize {
                self.0 as usize
            }
        }
    )*};
}

ids! {
    /// Something that one instruction or one block parameter defines, once.
    Value,
    Block,
    /// Space in the stack frame of a function.
    Slot,
    Func,
    DataId
}

/// What a value is to the machine.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Type {
    I8,
    I16,
    I32,
    I64,
    I128,
    F32,
    F64,
    /// An address in an address space. Space 0 is the memory that programs use.
    Ptr(u8),
    /// Equal lanes next to each other.
    Vector(Lane, u8),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Lane {
    I8,
    I16,
    I32,
    I64,
    F32,
    F64,
}

pub const PTR: Type = Type::Ptr(0);

impl Lane {
    pub fn of(self) -> Type {
        match self {
            Lane::I8 => Type::I8,
            Lane::I16 => Type::I16,
            Lane::I32 => Type::I32,
            Lane::I64 => Type::I64,
            Lane::F32 => Type::F32,
            Lane::F64 => Type::F64,
        }
    }
}

impl Type {
    /// Bytes in memory.
    pub fn size(self) -> u32 {
        match self {
            Type::I8 => 1,
            Type::I16 => 2,
            Type::I32 | Type::F32 => 4,
            Type::I64 | Type::F64 | Type::Ptr(_) => 8,
            Type::I128 => 16,
            Type::Vector(l, n) => l.of().size() * n as u32,
        }
    }
    pub fn bits(self) -> u32 {
        8 * self.size()
    }
    /// The type of one lane; a type that is no vector is its own lane.
    pub fn lane(self) -> Type {
        if let Type::Vector(l, _) = self { l.of() } else { self }
    }
    pub fn is_int(self) -> bool {
        matches!(self, Type::I8 | Type::I16 | Type::I32 | Type::I64 | Type::I128)
    }
    pub fn is_float(self) -> bool {
        matches!(self, Type::F32 | Type::F64)
    }
    pub fn is_ptr(self) -> bool {
        matches!(self, Type::Ptr(_))
    }
    /// The integer type of a number of bytes.
    pub fn int(bytes: u64) -> Option<Type> {
        Some(match bytes {
            1 => Type::I8,
            2 => Type::I16,
            4 => Type::I32,
            8 => Type::I64,
            16 => Type::I128,
            _ => return None,
        })
    }
}

/// What is known about a value that comes from outside: a parameter, a result, or what a load reads.
/// Whoever produces the value guarantees it; a fact that does not hold makes the program undefined.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Facts {
    /// While the function runs, the memory that is reached through this pointer is reached in no other
    /// way, if anything writes to it.
    pub no_alias: bool,
    /// Nothing is written through this pointer.
    pub read_only: bool,
    pub non_null: bool,
    /// So many bytes can be read behind the pointer.
    pub bytes: u64,
    /// The address is a multiple of this. 0 says nothing.
    pub align: u32,
    /// The smallest and the largest number, as numbers without a sign.
    pub range: Option<(u128, u128)>,
    /// How a small number is extended to a register in the calling convention of C.
    pub extend: Extend,
    /// What a pointer means there.
    pub passing: Passing,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Extend {
    #[default]
    No,
    Zero,
    Sign,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Param {
    pub ty: Type,
    pub facts: Facts,
}

impl Param {
    pub fn new(ty: Type) -> Param {
        Param { ty, facts: Facts::default() }
    }
}

/// What a pointer means in a signature of C, besides being one (rule 7).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Passing {
    #[default]
    Value,
    /// The callee gets a copy of the bytes behind it, which lies among the arguments on the stack. For the callee, this
    /// is the address of the copy.
    Copy,
    /// Where the result goes. It is the first parameter, and there are no other results.
    Result,
}

/// How a function is called, and what that may do.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Signature {
    /// By the rules of the target's C compiler, not by Opoka's own.
    pub c: bool,
    pub params: Vec<Param>,
    /// If a function of C takes more than its declaration names: how many of the parameters are named. The signature
    /// of a call has the others too.
    pub named: Option<u32>,
    pub results: Vec<Param>,
    pub may: Effects,
}

impl Signature {
    /// Whether whoever calls with this signature can call a function with the other one.
    pub fn fits(&self, other: &Signature) -> bool {
        let like = |a: &[Param], b: &[Param]| {
            a.iter().map(|p| p.ty).eq(b.iter().map(|p| p.ty))
                && a.iter().zip(b).all(|(a, b)| a.facts.passing == b.facts.passing && (a.facts.passing == Passing::Value || (a.facts.bytes, a.facts.align) == (b.facts.bytes, b.facts.align)))
        };
        self.c == other.c && self.named == other.named && like(&self.params, &other.params) && like(&self.results, &other.results)
    }
    /// Of a function that only this module can have made, because no other code calls functions this
    /// way. [`effects::infer`] finds out what it may do.
    pub fn own() -> Signature {
        Signature { may: Effects::NONE, ..Signature::default() }
    }
}

impl Default for Signature {
    /// Of a function about which nothing is known: it may do anything.
    fn default() -> Signature {
        Signature { c: false, params: Vec::new(), named: None, results: Vec::new(), may: Effects::ALL }
    }
}

/// What a function may do besides calculating and using memory. These are Opoka's effects.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Effects {
    pub alloc: bool,
    pub block: bool,
    pub io: bool,
    pub suspend: bool,
    pub trap: bool,
}

impl Effects {
    pub const ALL: Effects = Effects { alloc: true, block: true, io: true, suspend: true, trap: true };
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Attributes {
    /// It is called rarely, so its code should not be in the way.
    pub cold: bool,
    pub never_returns: bool,
    /// What the program says about inlining.
    pub inline: Option<bool>,
    /// Its code is that of its assembly alone, with nothing before and nothing after.
    pub naked: bool,
    /// Where it goes in the object file. What has a section of its own stays in the program, although
    /// nothing refers to it.
    pub section: Option<String>,
    /// Its address is a multiple of this. 0 says nothing.
    pub align: u32,
    /// What the processor needs for it, beyond what it needs for the whole module.
    pub features: Features,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Linkage {
    /// Only this module sees it.
    #[default]
    Local,
    Export,
    /// The same, but if another part of the program exports this name too, that one is used.
    Weak,
    /// It is defined elsewhere.
    Import,
    /// Other parts of the same program see it, and nobody else.
    Hidden,
}

impl Linkage {
    /// Other parts of a program can use it.
    pub fn is_exported(self) -> bool {
        matches!(self, Linkage::Export | Linkage::Weak | Linkage::Hidden)
    }
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Module {
    /// The machine that it is for, and what its processor has beyond the usual.
    pub target: &'static opoka_target::Target,
    pub features: Features,
    /// The files that positions refer to.
    pub files: Vec<String>,
    pub data: Vec<Data>,
    pub functions: Vec<Function>,
    /// The types of variables, for debuggers. The text form does not have them.
    pub types: Vec<names::Shown>,
}

/// The most bytes that all data of a module has together, and the most that a slot has. Offsets have
/// 32 bits, so nothing larger could be reached.
pub const MOST_BYTES: u64 = 1 << 30;

/// Bytes that exist while the program runs.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Data {
    pub name: String,
    pub linkage: Linkage,
    pub writable: bool,
    pub align: u32,
    pub bytes: Vec<u8>,
    /// Addresses that the linker writes: the offset, and what is there.
    pub addresses: Vec<(u32, Symbol)>,
    /// As for a function.
    pub section: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Symbol {
    Func(Func),
    /// Some bytes into the data.
    Data(DataId, i32),
}

/// A file, a line and a column. Code that was inlined can come from another file than its function.
/// Line 0 is no place: the compiler added the code.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Loc {
    pub file: u32,
    pub line: u32,
    pub column: u32,
}

impl Module {
    /// The name of a function or of data for the linker.
    pub fn name_of(&self, s: &Symbol) -> &str {
        match s {
            Symbol::Func(f) => &self.functions[f.index()].name,
            Symbol::Data(d, _) => &self.data[d.index()].name,
        }
    }
    /// The first function with floats or vectors, and where they are, or nowhere if it gets them.
    pub fn floats(&self) -> Option<(Func, Loc)> {
        let is = |t: &Type| t.is_float() || matches!(t, Type::Vector(..));
        self.functions.iter().enumerate().filter(|f| f.1.is_defined()).find_map(|(i, f)| {
            let gives = |x: &&Inst| x.results.iter().any(|r| f.values.get(r.index()).is_some_and(is));
            f.values.iter().any(is).then(|| (Func(i as u32), f.blocks.iter().flat_map(|b| &b.insts).find(gives).map_or(Loc::default(), |x| x.at)))
        })
    }
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Function {
    /// Its name for the linker.
    pub name: String,
    /// Its name for people.
    pub shown: String,
    pub linkage: Linkage,
    pub signature: Signature,
    pub attributes: Attributes,
    /// The file and the line of its declaration.
    pub place: Option<(u32, u32)>,
    pub slots: Vec<SlotData>,
    /// The variables that a debugger can show. Their slots stay in memory.
    pub variables: Vec<names::Variable>,
    /// The type of each value.
    pub values: Vec<Type>,
    /// The first block is the entry; its parameters are those of the function. A function that is
    /// defined elsewhere has none.
    pub blocks: Vec<BlockData>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct SlotData {
    pub size: u32,
    pub align: u32,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct BlockData {
    pub params: Vec<Value>,
    pub insts: Vec<Inst>,
    pub end: End,
    /// Where the end comes from.
    pub at: Loc,
    /// It runs rarely.
    pub cold: bool,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Inst {
    pub results: Vec<Value>,
    pub op: Op,
    pub at: Loc,
}

/// Where memory is accessed: a base and a number of bytes from it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Address {
    pub base: Base,
    pub offset: i32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Base {
    Value(Value),
    Slot(Slot),
    Data(DataId),
}

impl From<Value> for Address {
    fn from(v: Value) -> Address {
        Address { base: Base::Value(v), offset: 0 }
    }
}
impl From<Slot> for Address {
    fn from(s: Slot) -> Address {
        Address { base: Base::Slot(s), offset: 0 }
    }
}
impl From<DataId> for Address {
    fn from(d: DataId) -> Address {
        Address { base: Base::Data(d), offset: 0 }
    }
}
impl Address {
    pub fn plus(self, bytes: i32) -> Address {
        Address { offset: self.offset + bytes, ..self }
    }
}

/// How memory is accessed.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Access {
    /// The address is a multiple of this.
    pub align: u32,
    /// The access happens exactly once, as it stands, and in order with other ones like it.
    pub volatile: bool,
    /// Nothing ever changes this memory.
    pub constant: bool,
    /// For a load: the smallest and the largest number that is there.
    pub range: Option<(u128, u128)>,
    /// For a load: something has stored to all its bytes. Otherwise nobody knows what it gives, and two
    /// loads can give different numbers.
    pub written: bool,
}

impl Access {
    pub fn aligned(align: u32) -> Access {
        Access { align, volatile: false, constant: false, range: None, written: false }
    }
}

macro_rules! names {
    ($($(#[$doc:meta])* $name:ident { $($(#[$d:meta])* $variant:ident = $text:literal),* $(,)? })*) => {$(
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        pub enum $name { $($(#[$d])* $variant),* }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),*];
            /// Its name in text.
            pub fn name(self) -> &'static str {
                match self { $($name::$variant => $text),* }
            }
            pub fn named(text: &str) -> Option<$name> {
                match text { $($text => Some($name::$variant),)* _ => None }
            }
        }
    )*};
}

names! {
    /// From one value to one of the same type.
    Unary {
        Neg = "neg",
        Not = "not",
        CountOnes = "popcnt",
        LeadingZeros = "clz",
        TrailingZeros = "ctz",
        SwapBytes = "bswap",
        ReverseBits = "bitrev",
        FloatNeg = "fneg",
        FloatAbs = "fabs",
        Sqrt = "sqrt",
        Floor = "floor",
        Ceil = "ceil",
        Truncate = "ftrunc",
        /// To the nearest whole number; halves go to the even one.
        Nearest = "nearest",
    }
    /// From two values of a type to one of the same type.
    Binary {
        Add = "add",
        Sub = "sub",
        Mul = "mul",
        /// The divisor must not be zero, and the quotient must fit the type.
        DivSigned = "sdiv",
        DivUnsigned = "udiv",
        RemSigned = "srem",
        RemUnsigned = "urem",
        And = "and",
        Or = "or",
        Xor = "xor",
        /// Shifts take the amount modulo the width.
        Shl = "shl",
        ShrSigned = "ashr",
        ShrUnsigned = "lshr",
        MinSigned = "smin",
        MinUnsigned = "umin",
        MaxSigned = "smax",
        MaxUnsigned = "umax",
        FloatAdd = "fadd",
        FloatSub = "fsub",
        FloatMul = "fmul",
        FloatDiv = "fdiv",
        FloatRem = "frem",
        /// The size of the first with the sign of the second.
        CopySign = "copysign",
    }
    /// The result modulo 2^N, and whether the exact one is another.
    Overflowing {
        AddSigned = "sadd.over",
        AddUnsigned = "uadd.over",
        SubSigned = "ssub.over",
        SubUnsigned = "usub.over",
        MulSigned = "smul.over",
        MulUnsigned = "umul.over",
    }
    Compare {
        Equal = "eq",
        NotEqual = "ne",
        LessSigned = "slt",
        LessEqualSigned = "sle",
        GreaterSigned = "sgt",
        GreaterEqualSigned = "sge",
        LessUnsigned = "ult",
        LessEqualUnsigned = "ule",
        GreaterUnsigned = "ugt",
        GreaterEqualUnsigned = "uge",
    }
    /// With NaN, only `ne` is true.
    FloatCompare {
        Equal = "eq",
        NotEqual = "ne",
        Less = "lt",
        LessEqual = "le",
        Greater = "gt",
        GreaterEqual = "ge",
    }
    Convert {
        /// The low bits.
        Reduce = "reduce",
        ExtendSigned = "sext",
        ExtendUnsigned = "uext",
        Promote = "fpromote",
        Demote = "fdemote",
        FromSigned = "sint.to.float",
        FromUnsigned = "uint.to.float",
        /// Toward zero, clamped to the type; NaN gives 0.
        ToSigned = "float.to.sint",
        ToUnsigned = "float.to.uint",
        /// The same bits as another type of the same size.
        Bits = "bits",
        /// The number of an address. The pointer can be made again from it.
        PtrToInt = "ptr.to.int",
        IntToPtr = "int.to.ptr",
        /// The same memory through another address space.
        Space = "space",
    }
    /// How an atomic access orders the accesses around it (CON-14).
    Order {
        Relaxed = "relaxed",
        Acquire = "acquire",
        Release = "release",
        AcquireRelease = "acq_rel",
        Sequential = "seq_cst",
    }
    Update {
        Swap = "swap",
        Add = "add",
        Sub = "sub",
        And = "and",
        Or = "or",
        Xor = "xor",
        MinSigned = "smin",
        MinUnsigned = "umin",
        MaxSigned = "smax",
        MaxUnsigned = "umax",
    }
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Op {
    /// A number by its bits, or a pointer that leads to nothing.
    Int(Type, u128),
    /// A float by its bits.
    Float(Type, u64),
    Func(Func),
    Address(Address),
    /// A pointer, moved by a number of steps of so many bytes.
    Offset(Value, Value, u32),
    Unary(Unary, Value),
    Binary(Binary, Value, Value),
    Overflowing(Overflowing, Value, Value),
    /// The result of a comparison is an `i8`: 1 or 0. Of vectors, each lane is all ones or all zeros.
    Compare(Compare, Value, Value),
    FloatCompare(FloatCompare, Value, Value),
    /// The second operand if the first is not 0, and the third if it is.
    Select(Value, Value, Value),
    Convert(Convert, Value, Type),
    Load(Type, Address, Access),
    Store(Value, Address, Access),
    /// Copies bytes to the first pointer from the second. They may only overlap if it says so.
    Copy { to: Value, from: Value, bytes: Value, align: u32, overlap: bool },
    /// Sets bytes to the value of an `i8`.
    Fill { to: Value, byte: Value, bytes: Value, align: u32 },
    AtomicLoad(Type, Address, Order),
    AtomicStore(Value, Address, Order),
    /// Changes memory with one operand, and gives the value before.
    AtomicUpdate(Update, Address, Value, Order),
    /// Stores the third operand if the memory holds the second, and gives the value before. The orders
    /// are those of success and of failure.
    AtomicExchange(Address, Value, Value, Order, Order),
    /// Orders the accesses around it. With `true`, only for a signal handler of the same thread: no
    /// instruction, but the compiler moves nothing across it.
    Fence(Order, bool),
    /// Tells the processor that the program waits in a loop.
    Pause,
    Call(Callee, Vec<Value>),
    /// A vector with the same number in each lane.
    Splat(Value, u8),
    Lane(Value, u8),
    /// The first operand with another number in one lane.
    WithLane(Value, u8, Value),
    /// Lanes of two vectors: those of the second come after those of the first.
    Shuffle(Value, Value, Vec<u8>),
    Asm(Box<Asm>),
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Callee {
    Known(Func),
    Pointer(Value, Box<Signature>),
}

/// Instructions in the target's own language.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct Asm {
    /// `{0}` stands for the first operand, and so on; `{{` and `}}` for braces.
    pub template: String,
    pub operands: Vec<AsmOperand>,
    pub options: AsmOptions,
}

impl Asm {
    /// The functions and the data that it names.
    pub fn symbols(&self) -> impl Iterator<Item = &Symbol> {
        self.operands.iter().filter_map(|o| if let Register::Symbol(s) = &o.register { Some(s) } else { None })
    }
    pub fn symbols_mut(&mut self) -> impl Iterator<Item = &mut Symbol> {
        self.operands.iter_mut().filter_map(|o| if let Register::Symbol(s) = &mut o.register { Some(s) } else { None })
    }
}

/// An operand that takes a value, gives one or both. If it does neither, the block overwrites the
/// register.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct AsmOperand {
    pub register: Register,
    pub input: Option<Value>,
    /// The type of the result that the operand gives.
    pub output: Option<Type>,
    /// It is written after all inputs have been read, so it can share a register with one.
    pub late: bool,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Register {
    /// Any register of a class, such as `reg`.
    Class(String),
    Named(String),
    /// None: the name of a function or of data stands in the template itself.
    Symbol(Symbol),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct AsmOptions {
    /// The results depend only on the inputs, and nothing else happens.
    pub pure: bool,
    pub no_memory: bool,
    pub read_only: bool,
    pub no_stack: bool,
    pub keeps_flags: bool,
    pub no_return: bool,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Target {
    pub block: Block,
    pub args: Vec<Value>,
}

impl From<Block> for Target {
    fn from(block: Block) -> Target {
        Target { block, args: Vec::new() }
    }
}

/// What happens at the end of a block.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum End {
    Jump(Target),
    /// To the first target if the value is not 0. The last part says which way is taken most times.
    Branch(Value, Target, Target, Option<bool>),
    Switch(Value, Vec<(u128, Target)>, Target),
    Return(Vec<Value>),
    /// Stops the program.
    Trap,
    /// Is never reached. If it is, the program is undefined.
    Unreachable,
}

/// What an operation does besides giving its results.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Does {
    /// Nothing: it can be left out if no one needs its results, done twice, or done earlier.
    Nothing,
    /// Nothing, but it must not be done earlier than where it stands.
    NothingHere,
    Reads,
    /// It writes, orders or does something that others see.
    Writes,
}

impl Op {
    pub fn does(&self) -> Does {
        match self {
            Op::Binary(Binary::DivSigned | Binary::DivUnsigned | Binary::RemSigned | Binary::RemUnsigned, ..) => Does::NothingHere,
            Op::Load(_, _, a) if a.volatile => Does::Writes,
            Op::Load(..) => Does::Reads,
            Op::Asm(a) if a.options.pure => Does::NothingHere,
            Op::Store(..) | Op::Copy { .. } | Op::Fill { .. } | Op::Fence(..) | Op::Pause | Op::Call(..) | Op::Asm(_) => Does::Writes,
            // Even a read orders what is around it.
            Op::AtomicLoad(..) | Op::AtomicStore(..) | Op::AtomicUpdate(..) | Op::AtomicExchange(..) => Does::Writes,
            _ => Does::Nothing,
        }
    }

    /// Calls `f` for each value that it uses.
    pub fn uses(&self, f: &mut dyn FnMut(Value)) {
        // A copy is changed instead of the original, so that there is one list of operands.
        self.clone().uses_mut(&mut |v| f(*v));
    }
    pub fn uses_mut(&mut self, f: &mut dyn FnMut(&mut Value)) {
        let of = |a: &mut Address, f: &mut dyn FnMut(&mut Value)| {
            if let Base::Value(v) = &mut a.base {
                f(v);
            }
        };
        match self {
            Op::Int(..) | Op::Float(..) | Op::Func(_) | Op::Fence(..) | Op::Pause => {}
            Op::Address(a) | Op::Load(_, a, _) | Op::AtomicLoad(_, a, _) => of(a, f),
            Op::Unary(_, a) | Op::Convert(_, a, _) | Op::Splat(a, _) | Op::Lane(a, _) => f(a),
            Op::Offset(a, b, _) | Op::Binary(_, a, b) | Op::Overflowing(_, a, b) | Op::Compare(_, a, b) | Op::FloatCompare(_, a, b) | Op::WithLane(a, _, b) | Op::Shuffle(a, b, _) => {
                f(a);
                f(b);
            }
            Op::Select(a, b, c) | Op::Copy { to: a, from: b, bytes: c, .. } | Op::Fill { to: a, byte: b, bytes: c, .. } => {
                f(a);
                f(b);
                f(c);
            }
            Op::Store(v, a, _) | Op::AtomicStore(v, a, _) => {
                f(v);
                of(a, f);
            }
            Op::AtomicUpdate(_, a, v, _) => {
                of(a, f);
                f(v);
            }
            Op::AtomicExchange(a, v, w, _, _) => {
                of(a, f);
                f(v);
                f(w);
            }
            Op::Call(c, args) => {
                if let Callee::Pointer(p, _) = c {
                    f(p);
                }
                args.iter_mut().for_each(f);
            }
            Op::Asm(a) => a.operands.iter_mut().filter_map(|o| o.input.as_mut()).for_each(f),
        }
    }
    pub fn address(&self) -> Option<&Address> {
        match self {
            Op::Address(a) | Op::Load(_, a, _) | Op::Store(_, a, _) | Op::AtomicLoad(_, a, _) | Op::AtomicStore(_, a, _) | Op::AtomicUpdate(_, a, ..) | Op::AtomicExchange(a, ..) => Some(a),
            _ => None,
        }
    }
    pub fn address_mut(&mut self) -> Option<&mut Address> {
        match self {
            Op::Address(a) | Op::Load(_, a, _) | Op::Store(_, a, _) | Op::AtomicLoad(_, a, _) | Op::AtomicStore(_, a, _) | Op::AtomicUpdate(_, a, ..) | Op::AtomicExchange(a, ..) => Some(a),
            _ => None,
        }
    }
}

impl End {
    pub fn targets(&self) -> Vec<&Target> {
        match self {
            End::Jump(t) => vec![t],
            End::Branch(_, a, b, _) => vec![a, b],
            End::Switch(_, cases, other) => cases.iter().map(|c| &c.1).chain([other]).collect(),
            End::Return(_) | End::Trap | End::Unreachable => Vec::new(),
        }
    }
    /// One of the targets.
    pub fn target(&self, way: usize) -> &Target {
        match (self, way) {
            (End::Jump(t), 0) | (End::Branch(_, t, ..), 0) | (End::Branch(_, _, t, _), 1) => t,
            (End::Switch(_, cases, other), _) => cases.get(way).map_or(other, |c| &c.1),
            _ => panic!("this end has no target {way}"),
        }
    }
    pub fn targets_mut(&mut self) -> Vec<&mut Target> {
        match self {
            End::Jump(t) => vec![t],
            End::Branch(_, a, b, _) => vec![a, b],
            End::Switch(_, cases, other) => cases.iter_mut().map(|c| &mut c.1).chain([other]).collect(),
            End::Return(_) | End::Trap | End::Unreachable => Vec::new(),
        }
    }
    /// Calls `f` for each value that it uses, those that it hands to blocks included.
    pub fn uses(&self, f: &mut dyn FnMut(Value)) {
        self.clone().uses_mut(&mut |v| f(*v));
    }
    pub fn uses_mut(&mut self, f: &mut dyn FnMut(&mut Value)) {
        match self {
            End::Branch(v, ..) | End::Switch(v, ..) => f(v),
            End::Return(v) => v.iter_mut().for_each(&mut *f),
            _ => {}
        }
        for t in self.targets_mut() {
            t.args.iter_mut().for_each(&mut *f);
        }
    }
}

impl Function {
    pub fn is_defined(&self) -> bool {
        !self.blocks.is_empty()
    }
    pub fn ty(&self, v: Value) -> Type {
        self.values[v.index()]
    }

    /// The types of the results of an operation, if its operands exist.
    pub fn results_of(&self, module: &Module, op: &Op) -> Option<Vec<Type>> {
        let ty = |v: &Value| self.values.get(v.index()).copied();
        Some(match op {
            Op::Int(t, _) | Op::Float(t, _) | Op::Convert(_, _, t) | Op::Load(t, ..) | Op::AtomicLoad(t, ..) => vec![*t],
            Op::Func(_) => vec![PTR],
            Op::Address(a) => vec![match a.base {
                Base::Value(v) => ty(&v)?,
                _ => PTR,
            }],
            Op::Unary(_, a) | Op::Binary(_, a, _) | Op::Offset(a, ..) | Op::WithLane(a, ..) => vec![ty(a)?],
            Op::Shuffle(a, _, lanes) => match ty(a)? {
                Type::Vector(l, _) => vec![Type::Vector(l, lanes.len() as u8)],
                t => vec![t],
            },
            Op::Select(_, a, _) | Op::AtomicUpdate(_, _, a, _) | Op::AtomicExchange(_, a, ..) => vec![ty(a)?],
            Op::Overflowing(_, a, _) => vec![ty(a)?, Type::I8],
            Op::Compare(_, a, _) | Op::FloatCompare(_, a, _) => vec![match ty(a)? {
                Type::Vector(Lane::F32, n) => Type::Vector(Lane::I32, n),
                Type::Vector(Lane::F64, n) => Type::Vector(Lane::I64, n),
                t @ Type::Vector(..) => t,
                _ => Type::I8,
            }],
            Op::Splat(a, n) => vec![Type::Vector(lane_of(ty(a)?)?, *n)],
            Op::Lane(a, _) => vec![ty(a)?.lane()],
            Op::Call(Callee::Known(f), _) => module.functions.get(f.index())?.signature.results.iter().map(|r| r.ty).collect(),
            Op::Call(Callee::Pointer(_, s), _) => s.results.iter().map(|r| r.ty).collect(),
            Op::Asm(a) => a.operands.iter().filter_map(|o| o.output).collect(),
            Op::Store(..) | Op::Copy { .. } | Op::Fill { .. } | Op::AtomicStore(..) | Op::Fence(..) | Op::Pause => Vec::new(),
        })
    }

    /// Numbers the values in the order in which the text defines them, and leaves out numbers that
    /// nothing defines. After this, the text of a function is all there is to say about it.
    pub fn renumber(&mut self) {
        let mut new = vec![u32::MAX; self.values.len()];
        let mut types = Vec::with_capacity(self.values.len());
        for b in &self.blocks {
            for v in b.params.iter().chain(b.insts.iter().flat_map(|i| &i.results)) {
                new[v.index()] = types.len() as u32;
                types.push(self.values[v.index()]);
            }
        }
        self.values = types;
        let mut set = |v: &mut Value| v.0 = new[v.index()];
        for b in &mut self.blocks {
            b.params.iter_mut().for_each(&mut set);
            for i in &mut b.insts {
                i.results.iter_mut().for_each(&mut set);
                i.op.uses_mut(&mut set);
            }
            b.end.uses_mut(&mut set);
        }
    }
}

/// The lane that a scalar type can be.
pub fn lane_of(t: Type) -> Option<Lane> {
    Some(match t {
        Type::I8 => Lane::I8,
        Type::I16 => Lane::I16,
        Type::I32 => Lane::I32,
        Type::I64 => Lane::I64,
        Type::F32 => Lane::F32,
        Type::F64 => Lane::F64,
        _ => return None,
    })
}
