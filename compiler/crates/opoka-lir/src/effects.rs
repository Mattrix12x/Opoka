//! What functions may do besides calculating and using memory.
//!
//! Declarations are not enough for this. A function of the library may say with good reason that the
//! effects of something are counted elsewhere, as those of what an f-string is written to (TYP-24). An
//! optimiser that believes such a declaration would move calls that write past others that do. So
//! effects follow from what functions consist of and call. What is declared counts only for code that
//! nobody sees here: functions that are imported, and pointers that may lead to such. A pointer to a
//! function of Opoka's own convention leads to one of this module, because no other code has any.

use crate::*;
use rustc_hash::FxHashMap as HashMap;
use std::ops::{BitOr, BitOrAssign};

impl BitOr for Effects {
    type Output = Effects;
    fn bitor(self, x: Effects) -> Effects {
        Effects { alloc: self.alloc | x.alloc, block: self.block | x.block, io: self.io | x.io, suspend: self.suspend | x.suspend, trap: self.trap | x.trap }
    }
}

impl BitOrAssign for Effects {
    fn bitor_assign(&mut self, x: Effects) {
        *self = *self | x;
    }
}

impl Effects {
    pub const NONE: Effects = Effects { alloc: false, block: false, io: false, suspend: false, trap: false };
    pub const IO: Effects = Effects { io: true, ..Effects::NONE };
    pub const TRAP: Effects = Effects { trap: true, ..Effects::NONE };

    pub fn covers(self, x: Effects) -> bool {
        self | x == self
    }
    /// The effects that are here and not there.
    pub fn without(self, x: Effects) -> Effects {
        Effects { alloc: self.alloc & !x.alloc, block: self.block & !x.block, io: self.io & !x.io, suspend: self.suspend & !x.suspend, trap: self.trap & !x.trap }
    }
    pub fn names(self) -> Vec<&'static str> {
        let all = [(self.alloc, "alloc"), (self.block, "block"), (self.io, "io"), (self.suspend, "suspend"), (self.trap, "trap")];
        all.into_iter().filter(|e| e.0).map(|e| e.1).collect()
    }
}

/// The types of a function. A call through a pointer can only lead to one of the same types.
type Shape = (bool, Vec<Type>, Vec<Type>);

fn shape(s: &Signature) -> Shape {
    let types = |p: &[Param]| p.iter().map(|p| p.ty).collect();
    (s.c, types(&s.params), types(&s.results))
}

/// The functions that a pointer can lead to: those whose address is taken by code or by data, and those
/// that other code knows by name.
fn taken(m: &Module) -> Vec<Func> {
    let mut out = vec![false; m.functions.len()];
    let mut take = |f: Func| if let Some(x) = out.get_mut(f.index()) { *x = true };
    for (i, f) in m.functions.iter().enumerate() {
        // Another part of the same program was in the same module when it was found out whose address is taken.
        if f.linkage.is_exported() && f.linkage != Linkage::Hidden {
            take(Func(i as u32));
        }
        f.blocks.iter().flat_map(|b| &b.insts).for_each(|x| match &x.op {
            Op::Func(g) => take(*g),
            // What assembly does with a name is not known.
            Op::Asm(a) => a.symbols().for_each(|s| if let Symbol::Func(g) = s { take(*g) }),
            _ => {}
        });
    }
    m.data.iter().flat_map(|d| &d.addresses).for_each(|a| if let Symbol::Func(g) = a.1 { take(g) });
    (0..out.len() as u32).map(Func).filter(|f| out[f.index()]).collect()
}

/// What calls through pointers may do in a module, by the types of the function.
pub struct Pointers(HashMap<Shape, Effects>);

impl Pointers {
    pub fn of(m: &Module) -> Pointers {
        let mut out: HashMap<Shape, Effects> = HashMap::default();
        for f in taken(m) {
            let s = &m.functions[f.index()].signature;
            *out.entry(shape(s)).or_default() |= s.may;
        }
        Pointers(out)
    }
    pub fn lead_to(&self, s: &Signature) -> Effects {
        self.0.get(&shape(s)).copied().unwrap_or_default()
    }
}

/// What an instruction does by itself. A call does what the function does that is called.
pub fn of_op(op: &Op) -> Effects {
    match op {
        Op::Load(_, _, a) | Op::Store(_, _, a) if a.volatile => Effects::IO,
        Op::Asm(a) if !a.options.pure => Effects::IO,
        _ => Effects::NONE,
    }
}

/// Finds out what each function may do, and each call through a pointer. What the signature of such a
/// call says stays, because the pointer may come from elsewhere.
pub fn infer(m: &mut Module) {
    /// A function, as far as it matters here: what it does itself, and what it calls.
    struct Body {
        own: Effects,
        calls: Vec<Func>,
        pointers: Vec<usize>,
    }
    let mut shapes: HashMap<Shape, usize> = HashMap::default();
    let mut number = |s: &Signature| {
        let n = shapes.len();
        *shapes.entry(shape(s)).or_insert(n)
    };
    let bodies: Vec<Option<Body>> = m.functions.iter().map(|f| {
        let mut b = Body { own: Effects::NONE, calls: Vec::new(), pointers: Vec::new() };
        for block in &f.blocks {
            if matches!(block.end, End::Trap) {
                b.own.trap = true;
                continue;
            }
            for x in &block.insts {
                b.own |= of_op(&x.op);
                match &x.op {
                    Op::Call(Callee::Known(g), _) => b.calls.push(*g),
                    Op::Call(Callee::Pointer(_, s), _) => {
                        b.own |= s.may;
                        b.pointers.push(number(s));
                    }
                    _ => {}
                }
            }
        }
        b.calls.sort_unstable_by_key(|f| f.0);
        b.calls.dedup();
        b.pointers.sort_unstable();
        b.pointers.dedup();
        f.is_defined().then_some(b)
    }).collect();
    let targets: Vec<(Func, usize)> = taken(m).into_iter().map(|f| (f, number(&m.functions[f.index()].signature))).collect();
    // The least answer: nothing that no instruction asks for.
    let mut may: Vec<Effects> = m.functions.iter().zip(&bodies).map(|(f, b)| b.as_ref().map_or(f.signature.may, |b| b.own)).collect();
    let mut through = vec![Effects::NONE; shapes.len()];
    loop {
        let before = (may.clone(), through.clone());
        for (f, s) in &targets {
            through[*s] |= may[f.index()];
        }
        for (i, b) in bodies.iter().enumerate() {
            let Some(b) = b else { continue };
            for g in &b.calls {
                let more = may.get(g.index()).copied().unwrap_or(Effects::ALL);
                may[i] |= more;
            }
            b.pointers.iter().for_each(|s| may[i] |= through[*s]);
        }
        if before == (may.clone(), through.clone()) {
            break;
        }
    }
    for (f, e) in m.functions.iter_mut().zip(may) {
        f.signature.may = e;
        for x in f.blocks.iter_mut().flat_map(|b| &mut b.insts) {
            if let Op::Call(Callee::Pointer(_, s), _) = &mut x.op {
                let to = through[shapes[&shape(s)]];
                s.may |= to;
            }
        }
    }
}
