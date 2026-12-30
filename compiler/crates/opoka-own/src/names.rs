//! Places and positions in words.

use crate::Checker;
use opoka_mir::mir::{Place, Pos, Proj};
use opoka_types::cx::DefKind;
use opoka_types::ty::TyKind;

impl Checker<'_, '_, '_> {
    /// `line:column`
    pub fn at(&self, p: Pos) -> String {
        let (line, column) = self.cx.position(p.module as usize, p.start);
        format!("{line}:{column}")
    }

    /// The text of a part of the source, if it is short.
    pub fn source(&self, p: Pos) -> Option<&str> {
        let text = self.cx.modules[p.module as usize].text.get(p.start as usize..p.end as usize)?.trim_end_matches(';');
        (!text.is_empty() && text.len() <= 40 && !text.contains('\n')).then_some(text)
    }

    /// A place as the program would write it, or a description of a temporary.
    pub fn place_name(&self, p: &Place) -> String {
        let closure = self.known.closure.is_some() && p.local == 1;
        let mut out = match self.local_name(p.local) {
            Some(n) => n.to_string(),
            None => match self.source(self.mir.locals[p.local as usize].pos) {
                Some(text) => text.to_string(),
                None => return "a temporary value".into(),
            },
        };
        let mut before = self.mir.locals[p.local as usize].ty;
        let mut variant = 0;
        for (i, (step, ty)) in p.steps.iter().enumerate() {
            match step {
                // Members are reached through borrows without a sign.
                Proj::Deref if p.steps.get(i + 1).is_some_and(|s| matches!(s.0, Proj::Field(_) | Proj::Index(_))) => {}
                Proj::Deref => out = format!("*{out}"),
                Proj::Index(_) => out += "[..]",
                Proj::Variant(v) => variant = *v,
                Proj::Field(k) => {
                    match &*self.kind(before) {
                        TyKind::Adt(d, args) if self.cx.def(*d).kind == DefKind::Enum => {
                            let v = &self.cx.variants(*d)[variant as usize];
                            let _ = args;
                            out = if v.positional { format!("the payload of `{out}`") } else { format!("`{}` of `{out}`", v.fields[*k as usize].name) };
                            // Whatever is inside is not named further.
                            return out;
                        }
                        TyKind::Adt(d, args) => out = format!("{out}.{}", self.cx.fields(*d, 0, args)[*k as usize].name),
                        TyKind::Closure(c, _) if closure => out = self.cx.closures.borrow()[*c as usize].body.as_ref().map_or(out, |b| b.locals[*k as usize].name.clone()),
                        _ => out = format!("{out}.{k}"),
                    }
                    variant = 0;
                }
            }
            before = *ty;
        }
        // The text of a value without a name can be the whole path already, as in `TABLE.0`.
        if self.local_name(p.local).is_none()
            && let Some(text) = self.source(self.mir.locals[p.local as usize].pos)
            && out.strip_prefix(text).is_some_and(|more| text.ends_with(more))
        {
            return text.to_string();
        }
        out
    }
    /// The same in backquotes, unless it is a description already.
    pub fn quoted(&self, p: &Place) -> String {
        let name = self.place_name(p);
        if name.contains('`') || name.starts_with("a temporary") { name } else { format!("`{name}`") }
    }
}
