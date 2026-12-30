//! What a failed `assert` has compared, as text. The types say how, so nothing has to implement `Format`.

use crate::code::Val;
use crate::machine::{Fault, Machine};
use crate::memory::{Address, Wrong};
use opoka_mir::mir::{Callee, Instance, Mir, Operand, Place, Rvalue, StmtKind, Term};
use opoka_mir::Shape;
use opoka_types::cx::DefKind;
use opoka_types::hir::BinOp;
use opoka_types::ty::{Arg, Const, DefId, Ty, TyKind};

/// The operands of a comparison, with their types.
#[derive(Clone, Debug)]
pub(crate) struct Sides(pub (Val, Ty), pub (Val, Ty));

/// More than this is not shown of one value.
const LONGEST: usize = 300;

/// The two operands of the comparison that gave a condition its value, if a comparison did.
pub(crate) fn compared<'m>(mir: &'m Mir, name: impl Fn(DefId) -> String, block: usize, before: usize, cond: &Operand) -> Option<(&'m Operand, &'m Operand)> {
    let (Operand::Copy(p) | Operand::Move(p)) = cond else { return None };
    if !p.steps.is_empty() {
        return None;
    }
    let of = |to: &Place| to.local == p.local && to.steps.is_empty();
    for (i, s) in mir.blocks[block].stmts[..before].iter().enumerate().rev() {
        match &s.kind {
            StmtKind::Assign(to, Rvalue::Binary(op, a, b)) if of(to) && matches!(op, BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge) => return Some((a, b)),
            StmtKind::Assign(to, Rvalue::Not(o) | Rvalue::Use(o)) if of(to) => return compared(mir, name, block, i, o),
            StmtKind::Assign(to, _) if of(to) => return None,
            _ => {}
        }
    }
    let mut calls = mir.blocks.iter().filter_map(|b| match &b.term {
        Term::Call(c) if c.next == Some(block as u32) && of(&c.dest) => Some(c),
        _ => None,
    });
    let c = calls.next()?;
    let Callee::Direct(Instance::Fn(f, _) | Instance::Provided(f, ..)) = &c.callee else { return None };
    let ([a, b], None) = (&c.args[..], calls.next()) else { return None };
    matches!(name(*f).as_str(), "eq" | "ne" | "lt" | "le" | "gt" | "ge").then_some((a, b))
}

/// Two long texts from a little before the first difference.
fn shorten(a: String, b: String) -> (String, String) {
    let same = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    let cut = |s: String| {
        let skip = if same > 60 && s.chars().count() > LONGEST { same - 40 } else { 0 };
        let mut t: String = s.chars().skip(skip).take(LONGEST).collect();
        if skip > 0 {
            t.insert(0, '…');
        }
        if s.chars().count() > skip + LONGEST {
            t.push('…');
        }
        t
    };
    (cut(a), cut(b))
}

impl Machine<'_, '_, '_> {
    pub(crate) fn sides(&self, s: &Sides, base: Address) -> Option<(String, String)> {
        let one = |v: &(Val, Ty)| {
            let mut out = String::new();
            self.show_bits(v.1, self.get(&v.0, base).ok()?, &mut out).ok()?;
            Some(out)
        };
        Some(shorten(one(&s.0)?, one(&s.1)?))
    }

    /// A value that is at most a pair.
    fn show_bits(&self, t: Ty, v: u128, out: &mut String) -> Result<(), Fault> {
        let (first, second) = (v as u64, (v >> 64) as u64);
        let kind = self.layouts.cx.types.kind(t);
        match &*kind {
            TyKind::Bool => *out += if v & 1 == 1 { "true" } else { "false" },
            TyKind::Char => *out += &format!("{:?}", char::from_u32(v as u32).unwrap_or('\u{fffd}')),
            TyKind::Float(32) => *out += &format!("{:?}", f32::from_bits(v as u32)),
            TyKind::Float(_) => *out += &format!("{:?}", f64::from_bits(first)),
            TyKind::Int(int) => {
                let unused = 128 - int.bits();
                *out += &if int.signed() { ((v << unused) as i128 >> unused).to_string() } else { (v << unused >> unused).to_string() };
            }
            TyKind::Str => *out += &format!("{:?}", String::from_utf8_lossy(self.memory.bytes(first, second)?)),
            TyKind::Span(e) | TyKind::SpanMut(e) => self.show_list(*e, first, second, out)?,
            TyKind::Ref(e) | TyKind::RefMut(e) if !opoka_mir::is_object(self.layouts.cx, *e) => self.show(*e, first, out)?,
            TyKind::Static(e) => self.show_bits(*e, v, out)?,
            TyKind::Ptr(_) | TyKind::PtrMut(_) => *out += &format!("{first:#x}"),
            _ => *out += "..",
        }
        Ok(())
    }

    fn show_list(&self, e: Ty, at: Address, count: u64, out: &mut String) -> Result<(), Fault> {
        let size = self.stride(e)?;
        out.push('[');
        for i in 0..count {
            if i > 0 {
                *out += ", ";
            }
            // `shorten` has to find a difference far inside, and the text must end somewhere.
            if out.len() > 100_000 {
                *out += "..";
                break;
            }
            self.show(e, at + i * size, out)?;
        }
        out.push(']');
        Ok(())
    }

    fn stride(&self, t: Ty) -> Result<u64, Fault> {
        self.layouts.of(t).map(|l| l.size).map_err(|_| Fault::Wrong(Wrong("a type without a layout".into())))
    }

    /// The value at an address.
    fn show(&self, t: Ty, at: Address, out: &mut String) -> Result<(), Fault> {
        let cx = self.layouts.cx;
        let layout = self.layouts.of(t).map_err(|_| Fault::Wrong(Wrong("a type without a layout".into())))?;
        let kind = cx.types.kind(t);
        let parts = |variant: u32, offsets: &[u64], out: &mut String, names: Vec<String>| {
            let types = self.layouts.part_types(t, variant).unwrap_or_default();
            for (i, (t, o)) in types.iter().zip(offsets).enumerate() {
                if i > 0 {
                    *out += ", ";
                }
                if let Some(n) = names.get(i) {
                    *out += &format!("{n}: ");
                }
                self.show(*t, at + o, out)?;
            }
            Ok::<(), Fault>(())
        };
        match (&*kind, &layout.shape) {
            (TyKind::Tuple(e), Shape::Parts(offsets)) => {
                out.push('(');
                parts(0, offsets, out, Vec::new())?;
                *out += if e.len() == 1 { ",)" } else { ")" };
            }
            (TyKind::Array(e, Const::Value(n)), _) => self.show_list(*e, at, *n, out)?,
            (TyKind::Adt(d, args), shape) => {
                let def = cx.def(*d);
                let (name, path) = (def.name.to_string(), cx.path(*d));
                let element = || args.first().and_then(Arg::ty);
                match (path.as_str(), shape, element()) {
                    ("alloc.string.String", Shape::Parts(o), _) => {
                        let bytes = self.layouts.field_types(*d, 0, args)[0];
                        let Shape::Parts(of) = self.layouts.of(bytes).map_err(|_| Fault::Wrong(Wrong(String::new())))?.shape.clone() else { return Ok(()) };
                        let (p, n) = (self.memory.read(at + o[0] + of[0], 8)? as u64, self.memory.read(at + o[0] + of[2], 8)? as u64);
                        *out += &format!("{:?}", String::from_utf8_lossy(self.memory.bytes(p, n)?));
                    }
                    ("alloc.vec.Vec", Shape::Parts(o), Some(e)) => {
                        let (p, n) = (self.memory.read(at + o[0], 8)? as u64, self.memory.read(at + o[2], 8)? as u64);
                        self.show_list(e, p, n, out)?;
                    }
                    ("alloc.boxed.Box", Shape::Parts(o), Some(e)) if !opoka_mir::is_object(cx, e) => {
                        let p = self.memory.read(at + o[0], 8)? as u64;
                        self.show(e, p, out)?;
                    }
                    _ => {
                        let library = cx.modules.get(cx.def(*d).module).is_none_or(|m| m.library);
                        let is_enum = def.kind == DefKind::Enum;
                        let public = |variant: u32| cx.fields(*d, variant, args).iter().all(|f| f.public);
                        *out += &name;
                        let (variant, offsets) = match shape {
                            Shape::Parts(o) => (0, o.clone()),
                            Shape::Tagged { tag, tags, variants } => {
                                let v = self.memory.read(at, *tag)?;
                                let Some(i) = tags.iter().position(|t| *t == v) else { return Ok(()) };
                                (i as u32, variants[i].clone())
                            }
                            Shape::Nullable { payload, parts, pointer } => {
                                let null = self.memory.read(at + pointer, 8)? == 0;
                                if null { (1 - payload, Vec::new()) } else { (*payload, parts.clone()) }
                            }
                            // A struct of one part, or parts in one number.
                            _ => {
                                *out += "(..)";
                                return Ok(());
                            }
                        };
                        if is_enum {
                            *out += &format!(".{}", cx.variants(*d)[variant as usize].name);
                            if offsets.is_empty() {
                                return Ok(());
                            }
                        } else if library && !public(variant) {
                            *out += "(..)";
                            return Ok(());
                        }
                        let names = cx.fields(*d, variant, args).iter().map(|f| f.name.to_string()).filter(|n| !n.is_empty() && !n.starts_with(|c: char| c.is_ascii_digit())).collect();
                        out.push('(');
                        parts(variant, &offsets, out, names)?;
                        out.push(')');
                    }
                }
            }
            _ if layout.size <= 16 => self.show_bits(t, self.memory.read(at, layout.size)?, out)?,
            _ => *out += "..",
        }
        Ok(())
    }
}
