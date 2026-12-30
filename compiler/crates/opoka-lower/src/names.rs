//! Describes types for debuggers.

use crate::unit::Unit;
use opoka_lir::names::{Form, Part, Shown};
use opoka_mir::Shape;
use opoka_types::ty::{Ty, TyKind};

impl Unit<'_, '_> {
    /// The place of a type in the module's list.
    pub fn shown_type(&mut self, t: Ty) -> u32 {
        let cx = self.layouts.cx;
        let t = cx.types.plain(t);
        if let Some(i) = self.shown.get(&t) {
            return *i;
        }
        let i = self.module.types.len() as u32;
        self.shown.insert(t, i);
        let layout = self.layouts.of(t).ok();
        // A type can lead to itself, so it is in the list before it is described.
        self.module.types.push(Shown { name: cx.show(t), size: layout.as_ref().map_or(0, |l| l.size), form: Form::Bytes });
        let Some(layout) = layout else { return i };
        let kind = cx.types.kind(t);
        let view = |s: &mut Self, of: Ty| {
            let to = s.pointer_to(of);
            let count = s.shown_type(cx.types.usize());
            Form::Parts(vec![("pointer".into(), 0, to), ("length".into(), 8, count)])
        };
        let form = match &*kind {
            TyKind::Int(n) => if n.signed() { Form::Signed } else { Form::Unsigned },
            TyKind::Bool => Form::Bool,
            TyKind::Char => Form::Char,
            TyKind::Float(_) => Form::Float,
            TyKind::Str => view(self, cx.types.int(opoka_types::ty::Int::U(8))),
            TyKind::Span(e) | TyKind::SpanMut(e) => view(self, *e),
            TyKind::Ref(e) | TyKind::RefMut(e) | TyKind::Ptr(e) | TyKind::PtrMut(e) if layout.size == 8 => Form::Pointer(self.shown_type(*e)),
            TyKind::Array(e, _) => match layout.shape {
                Shape::Array { count, .. } => Form::Array(self.shown_type(*e), count),
                _ => Form::Bytes,
            },
            TyKind::Tuple(_) | TyKind::Adt(..) | TyKind::Closure(..) => self.shown_parts(t, &layout.shape),
            _ => Form::Bytes,
        };
        self.module.types[i as usize].form = form;
        i
    }

    /// A thin pointer to something, as part of a view.
    fn pointer_to(&mut self, of: Ty) -> u32 {
        let to = self.shown_type(of);
        self.module.types.push(Shown { name: String::new(), size: 8, form: Form::Pointer(to) });
        self.module.types.len() as u32 - 1
    }

    fn shown_parts(&mut self, t: Ty, shape: &Shape) -> Form {
        let cx = self.layouts.cx;
        let kind = cx.types.kind(t);
        // The names of the fields of a variant. What has none gets a number.
        let names = |variant: usize| -> Vec<String> {
            match &*kind {
                TyKind::Adt(d, _) => cx.variants(*d).get(variant).map_or(Vec::new(), |v| v.fields.iter().enumerate().map(|(i, f)| if v.positional { format!("_{i}") } else { f.name.clone() }).collect()),
                _ => Vec::new(),
            }
        };
        let mut parts = |variant: usize, offsets: &[u64]| -> Vec<Part> {
            let types = self.layouts.part_types(t, variant as u32).unwrap_or_default();
            let names = names(variant);
            offsets.iter().zip(types).enumerate().map(|(i, (at, ty))| (names.get(i).cloned().unwrap_or_else(|| format!("_{i}")), *at, self.shown_type(ty))).collect()
        };
        let variant = |i: usize| match &*kind {
            TyKind::Adt(d, _) => cx.variants(*d).get(i).map_or(String::new(), |v| v.name.clone()),
            _ => String::new(),
        };
        match shape {
            Shape::Parts(offsets) => Form::Parts(parts(0, offsets)),
            Shape::Tagged { tag, tags, variants } => Form::Choice(*tag, variants.iter().zip(tags).enumerate().map(|(i, (offsets, n))| (variant(i), *n, parts(i, offsets))).collect()),
            Shape::Nullable { payload, parts: offsets, .. } => Form::Choice(0, vec![(variant(*payload as usize), 0, parts(*payload as usize, offsets))]),
            _ => Form::Bytes,
        }
    }
}
