//! How C passes values. Numbers and pointers travel as they are. For structs, unions and numbers of 128 bits, each
//! processor has its rules: those of System V for x86-64, and the AAPCS64 for ARM. Both put small ones into
//! registers, in pieces of up to 8 bytes, and count how many registers are left. WebAssembly has no registers to
//! count: a struct of one number travels as that number, and everything else by its address. On Windows, what has 1, 2, 4
//! or 8 bytes travels as a number of that size, and everything else by its address.

use crate::unit::{declared, Answer, Class, Unit};
use opoka_lir::{Extend, Facts, Lane, Param, Passing, Signature, Type, PTR};
use opoka_mir::Shape;
use opoka_target::Arch;
use opoka_types::ty::{FnTy, Ty, TyKind};
use opoka_types::cx::Layout;

/// How one value travels.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Way {
    /// It has no bytes.
    Nothing,
    /// A number or a pointer, as it is.
    Scalar,
    /// Its bytes, in pieces: the type of each one and where it is in the value.
    Pieces(Vec<(Type, u64)>),
    /// A copy that lies among the arguments on the stack.
    Copy { size: u64, align: u64 },
    /// The address of a copy. For a result, the address of the place for it.
    Address,
}

/// How a function is called: its signature, and which of its parameters say what.
pub(crate) struct Plan {
    pub signature: Signature,
    /// For each parameter, how many places in front of it are only filled, and how it travels.
    pub params: Vec<(usize, Way)>,
    pub result: Way,
}

/// What the rules look at.
enum Shown {
    Nothing,
    Scalar(Param),
    /// A number of 128 bits on Windows. As a parameter it travels by its address, and as a result in a register for vectors.
    Wide,
    /// The size, the alignment, the alignment that its parts need, and its scalars with their places.
    Whole { size: u64, align: u64, natural: u64, parts: Vec<(u64, Type)> },
}

/// What is used up while parameters are placed, one after another.
struct Places {
    arch: Arch,
    windows: bool,
    general: u64,
    float: u64,
    stack: u64,
    params: Vec<Param>,
}

const ARM_REGISTERS: u64 = 8;

/// A register for vectors, which has a number of 128 bits as two halves.
const WIDE: Type = Type::Vector(Lane::I64, 2);

impl Unit<'_, '_> {
    /// How a function with the C convention is called.
    pub fn plan(&self, f: &FnTy) -> Answer<Plan> {
        let mut at = Places { arch: self.module.target.arch, windows: self.module.target.is_windows(), general: 0, float: 0, stack: 0, params: Vec::new() };
        let (result, results) = match self.shown(f.ret)? {
            Shown::Nothing => (Way::Nothing, Vec::new()),
            Shown::Scalar(p) => (Way::Scalar, vec![p]),
            Shown::Wide => (Way::Pieces(vec![(WIDE, 0)]), vec![Param::new(WIDE)]),
            Shown::Whole { size, align, natural: _, parts } => match at.registers(size, &parts) {
                Some(pieces) => {
                    let list = pieces.iter().map(|p| Param::new(p.0)).collect();
                    (Way::Pieces(pieces), list)
                }
                None => {
                    // ARM has a register for this address that no parameter takes.
                    at.general += (at.arch == Arch::X86_64) as u64;
                    at.params.push(memory(Passing::Result, size, align));
                    (Way::Address, Vec::new())
                }
            },
        };
        let mut params = Vec::new();
        for t in &f.params {
            let before = at.params.len();
            let way = match self.shown(*t)? {
                Shown::Nothing => Way::Nothing,
                Shown::Scalar(p) => {
                    at.scalar(p);
                    Way::Scalar
                }
                Shown::Whole { size, align, natural, parts } => {
                    // These lie on the stack, which is only aligned to 16 bytes there. ARM passes their address.
                    if align > 16 && at.arch == Arch::X86_64 && !at.windows {
                        return Err(self.failed(format!("this compiler cannot pass `{}` to or from C on {}, because it is aligned to {align} bytes; pass a pointer", self.layouts.cx.show(*t), at.arch.name())));
                    }
                    at.whole(size, align, natural, &parts)
                }
                Shown::Wide => at.address(16, 16),
            };
            let own = match &way {
                Way::Nothing => 0,
                Way::Pieces(p) => p.len(),
                _ => 1,
            };
            params.push((at.params.len() - before - own, way));
        }
        let signature = Signature { c: true, params: at.params, named: None, results, may: declared(&f.effects) };
        Ok(Plan { signature, params, result })
    }

    /// What C sees of a type.
    fn shown(&self, t: Ty) -> Answer<Shown> {
        let l = self.layout(t)?;
        if l.size == 0 {
            return Ok(Shown::Nothing);
        }
        let is_whole = matches!(&*self.kind(t), TyKind::Array(..)) || matches!(&l.shape, Shape::Parts(_));
        if let (false, Class::One(leaf)) = (is_whole, self.class(t)?)
            && leaf.ty != Type::I128 {
                let mut p = Param::new(leaf.ty);
                p.facts.extend = match &*self.kind(t) {
                    // Windows widens only what is true or false.
                    TyKind::Bool if self.module.target.is_windows() => Extend::Zero,
                    _ if !self.module.target.widens_arguments() || leaf.ty.size() >= 4 || !leaf.ty.is_int() => Extend::No,
                    // An enum is the number of its variant.
                    TyKind::Adt(d, _) => if matches!(self.layouts.cx.layout(*d), Some(Layout::Tag(i)) if i.signed()) { Extend::Sign } else { Extend::Zero },
                    TyKind::Int(i) if i.signed() => Extend::Sign,
                    _ => Extend::Zero,
                };
                return Ok(Shown::Scalar(p));
            }
        if !is_whole && self.module.target.is_windows() && matches!(self.class(t)?, Class::One(_)) {
            return Ok(Shown::Wide);
        }
        let mut parts = Vec::new();
        // More bytes than these never travel in registers.
        if l.size <= 32 && !self.scalars(t, 0, &mut parts)? {
            return Err(self.failed(format!("this compiler cannot pass `{}` to or from C; pass a pointer", self.layouts.cx.show(t))));
        }
        Ok(Shown::Whole { size: l.size, align: l.align, natural: self.natural(t)?, parts })
    }

    /// Adds every scalar of a value with its place. In a union, several are in the same place.
    fn scalars(&self, t: Ty, at: u64, out: &mut Vec<(u64, Type)>) -> Answer<bool> {
        let l = self.layout(t)?;
        if l.size == 0 {
            return Ok(true);
        }
        let t = self.layouts.cx.types.plain(t);
        match (&l.shape, &*self.kind(t)) {
            (Shape::Array { stride, count }, TyKind::Array(e, _)) => {
                for i in 0..*count {
                    if !self.scalars(*e, at + i * stride, out)? {
                        return Ok(false);
                    }
                }
            }
            (Shape::Parts(offsets), _) => return self.scalars_of(t, 0, offsets, at, out),
            // For C, this is a struct of the tag and a union of the payloads.
            (Shape::Tagged { tag, variants, .. }, _) => {
                out.push((at, Type::int(*tag).expect("a tag is a number")));
                for (i, offsets) in variants.iter().enumerate() {
                    if !self.scalars_of(t, i as u32, offsets, at, out)? {
                        return Ok(false);
                    }
                }
            }
            _ => match self.class(t)? {
                Class::One(leaf) => out.push((at, leaf.ty)),
                _ => return Ok(false),
            },
        }
        Ok(true)
    }

    fn scalars_of(&self, t: Ty, variant: u32, offsets: &[u64], at: u64, out: &mut Vec<(u64, Type)>) -> Answer<bool> {
        let Some(types) = self.layouts.part_types(t, variant) else { return Ok(false) };
        for (o, e) in offsets.iter().zip(types) {
            if !self.scalars(e, at + o, out)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The alignment that the parts of a type need. One that the type asks for itself does not count on ARM.
    fn natural(&self, t: Ty) -> Answer<u64> {
        let l = self.layout(t)?;
        let TyKind::Adt(d, args) = &*self.kind(self.layouts.cx.types.plain(t)) else { return Ok(l.align) };
        let mut most = match &l.shape {
            Shape::Parts(_) if self.layouts.cx.layout(*d) == Some(Layout::Packed) => return Ok(1),
            Shape::Parts(_) => 1,
            Shape::Tagged { tag, .. } => *tag,
            _ => return Ok(l.align),
        };
        for v in 0..self.layouts.cx.variants(*d).len() as u32 {
            for p in self.layouts.field_types(*d, v, args) {
                most = most.max(self.layout(p)?.align);
            }
        }
        Ok(most)
    }
}

fn memory(passing: Passing, bytes: u64, align: u64) -> Param {
    Param { ty: PTR, facts: Facts { passing, bytes, align: align as u32, non_null: true, ..Facts::default() } }
}

/// If a value consists of up to four numbers of one type of floats and nothing else, that type and their number.
fn floats(size: u64, parts: &[(u64, Type)]) -> Option<(Type, u64)> {
    let ty = parts.first()?.1;
    let count = size / ty.size() as u64;
    let each = |i: u64| parts.iter().any(|p| p.0 == i * ty.size() as u64);
    (ty.is_float() && parts.iter().all(|p| p.1 == ty) && count <= 4 && size == count * ty.size() as u64 && (0..count).all(each)).then_some((ty, count))
}

/// The pieces of a value in general registers: 8 bytes each, and what is left.
fn eights(size: u64, parts: &[(u64, Type)]) -> Vec<(Type, u64)> {
    let general = |t: Type| if t.is_float() { Type::int(t.size() as u64).expect("a float is as large as a number") } else { t };
    (0..size.div_ceil(8)).map(|i| (general(piece(size, parts, 8 * i, false)), 8 * i)).collect()
}

/// The type of the 8 bytes at a place, or of the last ones: that of the scalar that fills them, or a number.
fn piece(size: u64, parts: &[(u64, Type)], at: u64, float: bool) -> Type {
    let left = (size - at).min(8);
    let mut inside = parts.iter().filter(|p| p.0 < at + 8 && p.0 + p.1.size() as u64 > at);
    match (inside.next(), inside.next()) {
        (Some((o, t)), None) if *o == at && t.size() as u64 == left => *t,
        _ if float => if left == 4 { Type::F32 } else { Type::F64 },
        // What has another size is read as 8 bytes, from a copy that has them.
        _ => Type::int(left).unwrap_or(Type::I64),
    }
}

impl Places {
    /// The pieces of a value that can travel in registers. `None` says that it is in memory.
    fn registers(&self, size: u64, parts: &[(u64, Type)]) -> Option<Vec<(Type, u64)>> {
        match self.arch {
            Arch::X86_64 if self.windows => matches!(size, 1 | 2 | 4 | 8).then(|| vec![(Type::int(size).expect("it is one of these"), 0)]),
            Arch::X86_64 => {
                // Each 8 bytes go into a register for floats if there are only floats in them. Parts that are not
                // aligned, as in packed structs, are in memory.
                if size > 16 || parts.iter().any(|(at, t)| at % (t.size() as u64).min(8) != 0) {
                    return None;
                }
                let mut out = Vec::new();
                for at in (0..size).step_by(8) {
                    let mut inside = parts.iter().filter(|p| p.0 < at + 8 && p.0 + p.1.size() as u64 > at).peekable();
                    // Bytes that nothing uses do not travel.
                    if inside.peek().is_some() {
                        out.push((piece(size, parts, at, inside.all(|p| p.1.is_float())), at));
                    }
                }
                Some(out)
            }
            Arch::Aarch64 => match floats(size, parts) {
                Some((t, n)) => Some((0..n).map(|i| (t, i * t.size() as u64)).collect()),
                None if size > 16 => None,
                None => Some(eights(size, parts)),
            },
            // Functions there have one result at most, of 64 bits at most, or a vector.
            Arch::Wasm64 => match parts {
                [(0, t)] if t.size() as u64 == size && *t != Type::I128 => Some(vec![(*t, 0)]),
                _ => None,
            },
        }
    }

    fn scalar(&mut self, p: Param) {
        let (used, most) = match self.arch {
            Arch::Wasm64 => (&mut self.general, u64::MAX),
            _ if p.ty.is_float() => (&mut self.float, 8),
            Arch::X86_64 => (&mut self.general, 6),
            Arch::Aarch64 => (&mut self.general, ARM_REGISTERS),
        };
        if *used < most {
            *used += 1;
        } else {
            self.stack += 8;
        }
        self.params.push(p);
    }
    /// The address of a copy that the caller makes.
    fn address(&mut self, size: u64, align: u64) -> Way {
        self.scalar(Param { ty: PTR, facts: Facts { non_null: true, bytes: size, align: align as u32, ..Facts::default() } });
        Way::Address
    }
    /// Takes a place that says nothing.
    fn fill(&mut self, t: Type) {
        self.scalar(Param::new(t));
    }

    fn whole(&mut self, size: u64, align: u64, natural: u64, parts: &[(u64, Type)]) -> Way {
        match self.arch {
            Arch::X86_64 if self.windows => {
                let Some(pieces) = self.registers(size, parts) else { return self.address(size, align) };
                pieces.iter().for_each(|p| self.scalar(Param::new(p.0)));
                Way::Pieces(pieces)
            }
            Arch::X86_64 => {
                if let Some(pieces) = self.registers(size, parts) {
                    let float = pieces.iter().filter(|p| p.0.is_float()).count() as u64;
                    let general = pieces.len() as u64 - float;
                    // All of it is in registers, or nothing.
                    if self.general + general <= 6 && self.float + float <= 8 {
                        pieces.iter().for_each(|p| self.scalar(Param::new(p.0)));
                        return Way::Pieces(pieces);
                    }
                }
                let (size, align) = (size.next_multiple_of(8), align.max(8));
                if !self.stack.is_multiple_of(align) {
                    self.params.push(memory(Passing::Copy, 8, 8));
                    self.stack += 8;
                }
                self.params.push(memory(Passing::Copy, size, align));
                self.stack += size;
                Way::Copy { size, align }
            }
            Arch::Wasm64 => {
                let pieces = match parts {
                    [(0, Type::I128)] if size == 16 => Some(vec![(Type::I64, 0), (Type::I64, 8)]),
                    _ => self.registers(size, parts),
                };
                let Some(pieces) = pieces else { return self.address(size, align) };
                pieces.iter().for_each(|p| self.scalar(Param::new(p.0)));
                Way::Pieces(pieces)
            }
            Arch::Aarch64 => {
                if let Some((t, n)) = floats(size, parts) {
                    if self.float + n <= ARM_REGISTERS {
                        (0..n).for_each(|_| self.fill(t));
                        return Way::Pieces((0..n).map(|i| (t, i * t.size() as u64)).collect());
                    }
                    // Whoever comes later is on the stack too, even if registers are left.
                    while self.float < ARM_REGISTERS {
                        self.fill(Type::F64);
                    }
                    let pieces: Vec<_> = (0..size.div_ceil(8)).map(|i| (if size - 8 * i < 8 { Type::F32 } else { Type::F64 }, 8 * i)).collect();
                    pieces.iter().for_each(|p| self.scalar(Param::new(p.0)));
                    return Way::Pieces(pieces);
                }
                if size > 16 {
                    return self.address(size, align);
                }
                let pieces = eights(size, parts);
                // A value that needs 16 bytes of alignment begins at a register with an even number.
                if natural >= 16 && self.general < ARM_REGISTERS && !self.general.is_multiple_of(2) {
                    self.fill(Type::I64);
                }
                if self.general + pieces.len() as u64 > ARM_REGISTERS {
                    while self.general < ARM_REGISTERS {
                        self.fill(Type::I64);
                    }
                    if natural >= 16 && !self.stack.is_multiple_of(16) {
                        self.fill(Type::I64);
                    }
                }
                pieces.iter().for_each(|p| self.scalar(Param::new(p.0)));
                Way::Pieces(pieces)
            }
        }
    }
}
