//! How values lie in memory (MEM-32 to MEM-37), and which of them need destruction.

use opoka_types::cx::{Cx, DefKind, Layout as Attribute};
use opoka_types::ty::{Arg, Const, DefId, Int, TraitRef, Ty, TyKind};
use opoka_tree::field as f;
use rustc_hash::FxHashMap as HashMap;
use std::cell::RefCell;
use std::rc::Rc;

pub const POINTER: u64 = 8;

#[derive(Clone, PartialEq, Debug)]
pub enum Shape {
    /// An integer, a float, a `bool`, a `char` or a thin pointer.
    Scalar,
    /// A pointer and a length, a table of methods or a function.
    Pair,
    /// Tuples, structs, closures and unions: the offset of each part.
    Parts(Vec<u64>),
    Array { stride: u64, count: u64 },
    /// A tag of `tag` bytes at the start, then the payload: the offsets of each variant's parts.
    Tagged { tag: u64, tags: Vec<u128>, variants: Vec<Vec<u64>> },
    /// Two variants, told apart by a pointer in the payload that is never null (TYP-21).
    Nullable { payload: u32, parts: Vec<u64>, pointer: u64 },
    /// All parts in one integer: the first bit and the number of bits of each (MEM-36).
    Bits(Vec<(u32, u32)>),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Layout {
    pub size: u64,
    pub align: u64,
    pub shape: Shape,
}

/// Layouts and what follows from them, computed once for each type.
pub struct Layouts<'p, 'a> {
    pub cx: &'p Cx<'a>,
    layouts: RefCell<HashMap<Ty, Rc<Layout>>>,
    drops: RefCell<HashMap<Ty, bool>>,
    addresses: RefCell<HashMap<Ty, bool>>,
    /// The frames of functions that can pause. The ones without a frame are being looked at.
    pub(crate) frames: RefCell<HashMap<crate::mir::Instance, Option<Rc<crate::tasks::Frame>>>>,
}

/// A type that is not known yet, or is larger than memory.
#[derive(Debug)]
pub struct NoLayout;

type Answer<T> = Result<T, NoLayout>;

fn up(n: u64, align: u64) -> u64 {
    n.div_ceil(align) * align
}

impl<'p, 'a> Layouts<'p, 'a> {
    pub fn new(cx: &'p Cx<'a>) -> Layouts<'p, 'a> {
        Layouts { cx, layouts: RefCell::default(), drops: RefCell::default(), addresses: RefCell::default(), frames: RefCell::default() }
    }

    pub fn of(&self, t: Ty) -> Answer<Rc<Layout>> {
        if let Some(l) = self.layouts.borrow().get(&t) {
            return Ok(l.clone());
        }
        let l = Rc::new(self.compute(t)?);
        self.layouts.borrow_mut().insert(t, l.clone());
        Ok(l)
    }

    /// Whether a pointer or a borrow to this type carries more than an address.
    pub fn is_fat(&self, to: Ty) -> bool {
        matches!(&*self.cx.types.kind(to), TyKind::Dyn(_))
    }

    fn compute(&self, t: Ty) -> Answer<Layout> {
        use TyKind as T;
        let scalar = |size: u64| Layout { size, align: size, shape: Shape::Scalar };
        let pair = Layout { size: 2 * POINTER, align: POINTER, shape: Shape::Pair };
        Ok(match &*self.cx.types.kind(t) {
            T::Bool => scalar(1),
            T::Char => scalar(4),
            T::Int(i) => scalar(i.size()),
            T::Float(n) => scalar(*n as u64 / 8),
            T::Never => Layout { size: 0, align: 1, shape: Shape::Parts(Vec::new()) },
            T::Str | T::Span(_) | T::SpanMut(_) | T::Callable(_) => pair,
            T::Ref(e) | T::RefMut(e) | T::Ptr(e) | T::PtrMut(e) => if self.is_fat(*e) { pair } else { scalar(POINTER) },
            T::Fn(_) => scalar(POINTER),
            T::Static(e) => (*self.of(*e)?).clone(),
            T::Tuple(e) => self.parts(e, false, 0)?,
            T::Closure(..) => self.parts(&self.part_types(t, 0).expect("a closure has parts"), false, 0)?,
            T::Array(e, Const::Value(n)) => {
                let l = self.of(*e)?;
                let size = l.size.checked_mul(*n).filter(|s| *s <= i64::MAX as u64).ok_or(NoLayout)?;
                Layout { size, align: l.align, shape: Shape::Array { stride: l.size, count: *n } }
            }
            T::Adt(d, args) => self.declared(*d, args)?,
            T::Error | T::Param(..) | T::Proj(..) | T::Dyn(_) | T::Array(..) => return Err(NoLayout),
        })
    }

    /// Parts next to each other from an offset on. Unless the order is fixed, the ones with the
    /// largest alignment come first, so that no space is lost between them.
    fn parts(&self, types: &[Ty], in_order: bool, from: u64) -> Answer<Layout> {
        let layouts: Vec<Rc<Layout>> = types.iter().map(|t| self.of(*t)).collect::<Answer<_>>()?;
        let mut order: Vec<usize> = (0..types.len()).collect();
        if !in_order {
            order.sort_by_key(|i| std::cmp::Reverse(layouts[*i].align));
        }
        let (mut offsets, mut at, mut align) = (vec![0; types.len()], from, 1);
        for i in order {
            let l = &layouts[i];
            at = up(at, l.align);
            offsets[i] = at;
            at = at.checked_add(l.size).filter(|s| *s <= i64::MAX as u64).ok_or(NoLayout)?;
            align = align.max(l.align);
        }
        Ok(Layout { size: up(at, align), align, shape: Shape::Parts(offsets) })
    }

    pub fn field_types(&self, d: DefId, variant: u32, args: &[Arg]) -> Vec<Ty> {
        self.cx.fields(d, variant, args).iter().map(|x| self.cx.norm(x.ty, &[])).collect()
    }

    /// The types of the parts of a tuple, a closure, a struct, a union or a variant.
    pub fn part_types(&self, t: Ty, variant: u32) -> Option<Vec<Ty>> {
        Some(match &*self.cx.types.kind(t) {
            TyKind::Tuple(e) => e.clone(),
            TyKind::Adt(d, args) => self.field_types(*d, variant, args),
            TyKind::Closure(c, args) => {
                let captures = self.cx.closures.borrow()[*c as usize].captures.clone();
                captures.iter().map(|t| self.cx.norm(self.cx.types.subst(*t, args), &[])).collect()
            }
            _ => return None,
        })
    }

    /// Whether values of a type can hold the address of something.
    pub fn has_addresses(&self, t: Ty) -> bool {
        let t = self.cx.types.plain(t);
        if let Some(&known) = self.addresses.borrow().get(&t) {
            return known;
        }
        let found = match &*self.cx.types.kind(t) {
            TyKind::Int(_) | TyKind::Float(_) | TyKind::Bool | TyKind::Char => false,
            TyKind::Array(e, _) => self.has_addresses(*e),
            TyKind::Adt(d, _) => (0..self.cx.variants(*d).len() as u32).any(|v| self.part_types(t, v).is_some_and(|p| p.iter().any(|t| self.has_addresses(*t)))),
            _ => self.part_types(t, 0).is_none_or(|p| p.iter().any(|t| self.has_addresses(*t))),
        };
        self.addresses.borrow_mut().insert(t, found);
        found
    }

    /// Whether a type is an enum whose variants have no parts, so that a value is only its tag.
    pub fn is_choice(&self, t: Ty) -> bool {
        matches!(&*self.cx.types.kind(t), TyKind::Adt(d, args) if self.cx.def(*d).kind == DefKind::Enum && (0..self.cx.variants(*d).len() as u32).all(|v| self.field_types(*d, v, args).is_empty()))
    }

    fn declared(&self, d: DefId, args: &[Arg]) -> Answer<Layout> {
        let attribute = self.cx.layout(d);
        let raised = self.alignment(d);
        let mut l = match self.cx.def(d).kind {
            DefKind::Enum => self.enumeration(d, args, attribute)?,
            DefKind::Union => {
                let mut l = Layout { size: 0, align: 1, shape: Shape::Parts(Vec::new()) };
                let types = self.field_types(d, 0, args);
                for t in &types {
                    let x = self.of(*t)?;
                    l.size = l.size.max(x.size);
                    if attribute != Some(Attribute::Packed) {
                        l.align = l.align.max(x.align);
                    }
                }
                l.size = up(l.size, l.align);
                l.shape = Shape::Parts(vec![0; types.len()]);
                l
            }
            _ => {
                let types = self.field_types(d, 0, args);
                match attribute {
                    Some(Attribute::Bits(i)) => {
                        let mut at = 0;
                        let bits = types.iter().map(|t| {
                            let n = self.bits(*t);
                            at += n;
                            (at - n, n)
                        });
                        let shape = Shape::Bits(bits.collect());
                        Layout { size: i.size(), align: i.size(), shape }
                    }
                    Some(Attribute::Packed) => {
                        let mut at = 0;
                        let mut offsets = Vec::new();
                        for t in &types {
                            offsets.push(at);
                            at += self.of(*t)?.size;
                        }
                        Layout { size: at, align: 1, shape: Shape::Parts(offsets) }
                    }
                    a => self.parts(&types, a == Some(Attribute::C), 0)?,
                }
            }
        };
        if raised > l.align {
            l.align = raised;
            l.size = up(l.size, raised);
        }
        Ok(l)
    }

    /// The width of a field of a bit layout.
    pub fn bits(&self, t: Ty) -> u32 {
        match &*self.cx.types.kind(t) {
            TyKind::Bool => 1,
            TyKind::Int(i) => i.bits(),
            TyKind::Adt(d, _) => match self.cx.layout(*d) {
                Some(Attribute::Tag(i)) => i.bits(),
                _ => 0,
            },
            _ => 0,
        }
    }

    /// What `@align` asks for, or 1.
    pub fn alignment(&self, d: DefId) -> u64 {
        let n = self.cx.def(d).node;
        let attrs = match n.kind {
            opoka_tree::Kind::Struct => n.list(f::STRUCT_ATTRS),
            opoka_tree::Kind::Enum => n.list(f::ENUM_ATTRS),
            opoka_tree::Kind::Union => n.list(f::UNION_ATTRS),
            opoka_tree::Kind::Static => n.list(f::STATIC_ATTRS),
            opoka_tree::Kind::Fn => n.list(f::FN_ATTRS),
            _ => return 1,
        };
        let given = attrs.iter().find(|a| a.text(f::ATTR_NAME) == Some("align")).and_then(|a| a.list(f::ATTR_ARGS).first()?.text(f::ATTR_INT_VALUE));
        given.and_then(opoka_types::cx::parse_int).map_or(1, |x| x.0 as u64)
    }

    fn enumeration(&self, d: DefId, args: &[Arg], attribute: Option<Attribute>) -> Answer<Layout> {
        let count = self.cx.variants(d).len();
        let payloads: Vec<Vec<Ty>> = (0..count as u32).map(|v| self.field_types(d, v, args)).collect();
        if attribute.is_none() && count == 2
            && let Some(p) = payloads.iter().position(|p| p.len() == 1).filter(|p| payloads[1 - p].is_empty())
                && let Some(pointer) = self.pointer_in(payloads[p][0])? {
                    let l = self.parts(&payloads[p], true, 0)?;
                    let Shape::Parts(parts) = l.shape else { unreachable!("made of parts") };
                    return Ok(Layout { size: l.size, align: l.align, shape: Shape::Nullable { payload: p as u32, parts, pointer } });
                }
        let tag = match attribute {
            Some(Attribute::Tag(i)) => i.size(),
            Some(Attribute::C) => 4,
            _ if count <= 256 => 1,
            _ => 4,
        };
        let (mut size, mut align) = (tag, tag);
        let mut variants = Vec::new();
        for p in &payloads {
            // In C the payloads form a union after the tag, which starts at the largest alignment.
            let from = if attribute == Some(Attribute::C) {
                let mut most = tag;
                for t in payloads.iter().flatten() {
                    most = most.max(self.of(*t)?.align);
                }
                up(tag, most)
            } else {
                tag
            };
            let l = self.parts(p, attribute == Some(Attribute::C), from)?;
            let Shape::Parts(offsets) = l.shape else { unreachable!("made of parts") };
            size = size.max(l.size);
            align = align.max(l.align);
            variants.push(offsets);
        }
        Ok(Layout { size: up(size, align), align, shape: Shape::Tagged { tag, tags: self.cx.tags(d), variants } })
    }

    /// Where a type holds a pointer that is never null.
    fn pointer_in(&self, t: Ty) -> Answer<Option<u64>> {
        use TyKind as T;
        Ok(match &*self.cx.types.kind(t) {
            T::Ref(_) | T::RefMut(_) | T::Span(_) | T::SpanMut(_) | T::Str | T::Callable(_) | T::Fn(_) => Some(0),
            T::Static(e) => self.pointer_in(*e)?,
            T::Adt(d, _) if self.cx.is_lang(*d, "Box") => match &self.of(t)?.shape {
                Shape::Parts(offsets) => Some(offsets[0]),
                _ => None,
            },
            _ => None,
        })
    }

    /// Whether destroying a value of a type does anything.
    pub fn needs_drop(&self, t: Ty) -> bool {
        use TyKind as T;
        if let Some(&d) = self.drops.borrow().get(&t) {
            return d;
        }
        // A type that contains itself does so behind a pointer, whose owner has a destructor.
        self.drops.borrow_mut().insert(t, false);
        let any = |ts: &[Ty]| ts.iter().any(|t| self.needs_drop(*t));
        let d = match &*self.cx.types.kind(t) {
            T::Tuple(e) => any(e),
            T::Array(e, n) => *n != Const::Value(0) && self.needs_drop(*e),
            T::Adt(d, _) if self.cx.is_lang(*d, "ManuallyDrop") => false,
            T::Adt(d, args) => {
                self.cx.lang("Drop").is_some_and(|def| self.cx.prove(&TraitRef { def, args: vec![Arg::Ty(t)] }, &[]).is_some())
                    || self.cx.def(*d).kind != DefKind::Union && (0..self.cx.variants(*d).len() as u32).any(|v| any(&self.field_types(*d, v, args)))
            }
            T::Closure(..) => any(&self.part_types(t, 0).expect("a closure has parts")),
            T::Dyn(_) | T::Param(..) | T::Proj(..) => true,
            _ => false,
        };
        self.drops.borrow_mut().insert(t, d);
        d
    }

    /// Whether a value can change behind a shared borrow, because a part of it is an `Interior` or
    /// belongs to a device.
    pub fn changes_when_shared(&self, t: Ty) -> bool {
        self.holds(t, &["Interior", "Volatile"])
    }
    /// Whether a part of a value belongs to a device: every access to it does something (HW-1).
    pub fn is_of_device(&self, t: Ty) -> bool {
        self.holds(t, &["Volatile"])
    }
    /// Whether a value has one of these types of the language in it, not behind a pointer. It may, if
    /// the type is not known.
    fn holds(&self, t: Ty, lang: &[&str]) -> bool {
        use TyKind as T;
        let any = |v: u32| self.part_types(t, v).expect("it has parts").into_iter().any(|t| self.holds(t, lang));
        match &*self.cx.types.kind(t) {
            T::Tuple(_) | T::Closure(..) => any(0),
            T::Array(e, _) | T::Static(e) => self.holds(*e, lang),
            T::Adt(d, _) => lang.iter().any(|l| self.cx.is_lang(*d, l)) || (0..self.cx.variants(*d).len() as u32).any(any),
            T::Dyn(_) | T::Param(..) | T::Proj(..) | T::Error => true,
            _ => false,
        }
    }
}

/// The integer type that a scalar is stored as.
pub fn int_of(k: &TyKind) -> Option<Int> {
    Some(match k {
        TyKind::Int(i) => *i,
        TyKind::Bool => Int::U(8),
        TyKind::Char => Int::U(32),
        TyKind::Ref(_) | TyKind::RefMut(_) | TyKind::Ptr(_) | TyKind::PtrMut(_) | TyKind::Fn(_) => Int::Usize,
        _ => return None,
    })
}
