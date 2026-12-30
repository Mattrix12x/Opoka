//! The addresses in a value that has been calculated, for whoever stores it outside the interpreter.

use crate::machine::Machine;
use crate::memory::{is_ours, start, Address, Wrong};
use opoka_mir::mir::Instance;
use opoka_mir::Shape;
use opoka_types::ty::{Const, DefId, Ty, TyKind};
use std::collections::BTreeMap;

/// What an address stands for.
#[derive(Clone, Debug, PartialEq)]
pub enum Origin {
    /// Nothing here: null, or a number that the program has chosen.
    Number,
    Function(Instance),
    /// These bytes of the program, and an offset in them.
    Literal(Vec<u8>, u64),
    /// A static, and an offset in it.
    Static(DefId, u64),
    /// Memory that only exists while the value is calculated.
    Passing,
}

/// What a type says about an address in a value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Points {
    /// A function or a raw pointer. It may be a number.
    Anywhere,
    /// One value of a type.
    To(Ty),
    /// This many values, one after another.
    Many(Ty, u64),
    /// Something that only a running program has.
    Running,
}

impl Machine<'_, '_, '_> {
    pub fn origin(&self, a: Address) -> Origin {
        if !is_ours(a) {
            return Origin::Number;
        }
        if let Some(i) = self.instance_at(a) {
            return Origin::Function(i.clone());
        }
        let first = start(a);
        if let Some(d) = self.static_at(first) {
            return Origin::Static(d, a - first);
        }
        self.literal_at(first).map_or(Origin::Passing, |b| Origin::Literal(b.to_vec(), a - first))
    }

    /// The size of the values of a type that can hold addresses.
    pub fn size_of(&self, ty: Ty) -> Option<u64> {
        let ty = self.layouts.cx.types.plain(ty);
        self.layouts.of(ty).ok().filter(|_| self.layouts.has_addresses(ty)).map(|l| l.size)
    }
    /// The addresses in a value of a type, by their offset in it. Those behind them are not looked for.
    pub fn addresses(&self, at: Address, ty: Ty) -> Result<BTreeMap<u64, (Address, Points)>, Wrong> {
        let mut found = BTreeMap::new();
        self.collect(at, 0, ty, &mut found)?;
        Ok(found)
    }
    fn collect(&self, at: Address, offset: u64, ty: Ty, found: &mut BTreeMap<u64, (Address, Points)>) -> Result<(), Wrong> {
        let types = &self.layouts.cx.types;
        let ty = types.plain(ty);
        if !self.layouts.has_addresses(ty) {
            return Ok(());
        }
        let unknown = |_| Wrong("a part of a value has no size that is known".into());
        let l = self.layouts.of(ty).map_err(unknown)?;
        let word = |k: u64| self.memory().read(at + offset + k, 8).map(|v| v as u64);
        let mut parts: Vec<(u64, Ty)> = Vec::new();
        let mut variant = |v: u32, offsets: &[u64]| parts.extend(offsets.iter().copied().zip(self.layouts.part_types(ty, v).unwrap_or_default()));
        let points = match (&*types.kind(ty), &l.shape) {
            (TyKind::Fn(_) | TyKind::Ptr(_) | TyKind::PtrMut(_), _) if l.size == 8 => Some(Points::Anywhere),
            (TyKind::Ref(e), _) if l.size == 8 => Some(Points::To(*e)),
            (TyKind::Str, _) => Some(Points::Many(types.int(opoka_types::ty::Int::U(8)), word(8)?)),
            (TyKind::Span(e), _) => Some(Points::Many(*e, word(8)?)),
            (TyKind::Array(e, Const::Value(_)), Shape::Array { stride, count }) => {
                parts.extend((0..*count).map(|i| (i * stride, *e)));
                None
            }
            (_, Shape::Parts(o)) => {
                variant(0, o);
                None
            }
            (_, Shape::Tagged { tag, tags, variants }) => {
                let t = self.memory().read(at + offset, *tag)?;
                if let Some(v) = tags.iter().position(|x| *x == t) {
                    variant(v as u32, &variants[v]);
                }
                None
            }
            (_, Shape::Nullable { payload, parts: o, pointer }) => {
                if word(*pointer)? != 0 {
                    variant(*payload, o);
                }
                None
            }
            _ => Some(Points::Running),
        };
        if let Some(p) = points {
            // Parts of a union share a place. What one of them says about it is enough.
            found.entry(offset).or_insert((word(0)?, p));
        }
        for (k, t) in parts {
            self.collect(at, offset + k, t, found)?;
        }
        Ok(())
    }
}
