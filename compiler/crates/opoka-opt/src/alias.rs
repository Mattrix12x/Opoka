//! What pointers can lead to, and what operations and calls do to memory.
//!
//! Memory is divided into objects: the slots of the function, what is behind each of its parameters,
//! what `malloc` has just given, and everything else, which is outside. A pointer has a set of objects
//! that it can lead to. An object that nobody else knows, because no pointer to it has been stored or
//! handed to a function that keeps it, is only reached by pointers that say so. What is behind a
//! parameter that does not say `noalias` can be the same as what is behind others, or outside.

use opoka_lir::*;

/// What a function does to memory, for those that call it.
#[derive(Clone, PartialEq, Debug)]
pub struct Summary {
    /// It reads or writes memory that it does not reach through its parameters.
    pub reads: bool,
    pub writes: bool,
    pub params: Vec<Through>,
    /// It gives memory that nothing else leads to.
    pub fresh: bool,
}

/// What a function does with a pointer that it gets, and with those calculated from it.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Through {
    pub reads: bool,
    pub writes: bool,
    /// The pointer may be somewhere when the function has returned.
    pub keeps: bool,
}

impl Summary {
    /// Of a function about which nothing is known.
    pub fn unknown(params: usize) -> Summary {
        Summary { reads: true, writes: true, params: vec![Through { reads: true, writes: true, keeps: true }; params], fresh: false }
    }
    /// Of a function that is defined elsewhere. Some of C are known by their names, which C reserves where its
    /// library is.
    pub fn declared(f: &Function, hosted: bool) -> Summary {
        let n = f.signature.params.len();
        let nothing = Summary { reads: false, writes: false, params: vec![Through::default(); n], fresh: false };
        match f.name.as_str() {
            _ if !hosted || !f.signature.c || f.linkage != Linkage::Import => Summary::unknown(n),
            "malloc" | "aligned_alloc" => Summary { fresh: true, ..nothing },
            // The old memory is gone, and the new one can be at the same place.
            "realloc" if n == 2 => Summary { params: vec![Through { reads: true, writes: true, keeps: false }, Through::default()], ..nothing },
            // What is freed is gone, as if it had been written.
            "free" if n == 1 => Summary { params: vec![Through { reads: false, writes: true, keeps: false }], ..nothing },
            "write" if n == 3 => Summary { params: vec![Through::default(), Through { reads: true, ..Through::default() }, Through::default()], ..nothing },
            "abort" | "exit" => nothing,
            _ => Summary::unknown(n),
        }
    }
}

/// A set of objects. The first bit is all memory outside.
pub type Objects = u128;
const OUTSIDE: Objects = 1;

pub struct Alias<'a> {
    f: &'a Function,
    m: &'a Module,
    summaries: &'a [Option<Summary>],
    slots: Vec<Objects>,
    /// What each pointer can lead to.
    leads: Vec<Objects>,
    /// Objects that pointers from outside can lead to.
    shared: Objects,
    /// The parameters that have an object of their own.
    params: Vec<(usize, Objects)>,
    /// Objects that may be the same as others of these, or outside.
    loose: Objects,
    constants: Vec<Option<u128>>,
}

/// A place in memory: a base, an offset, and how many bytes from there, if that is known.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    pub at: Address,
    pub bytes: Option<u32>,
}

impl<'a> Alias<'a> {
    pub fn new(f: &'a Function, m: &'a Module, summaries: &'a [Option<Summary>]) -> Alias<'a> {
        let mut next = 1u32;
        let mut object = || {
            next += 1;
            // Those that have no bit left are outside.
            if next <= Objects::BITS { 1 << (next - 1) } else { OUTSIDE }
        };
        let slots: Vec<Objects> = f.slots.iter().map(|_| object()).collect();
        let mut leads = vec![0; f.values.len()];
        let (mut params, mut loose) = (Vec::new(), OUTSIDE);
        for (i, (v, p)) in f.blocks[0].params.iter().zip(&f.signature.params).enumerate() {
            if p.ty.is_ptr() {
                let o = object();
                leads[v.index()] = o;
                if !p.facts.no_alias {
                    loose |= o;
                }
                if o != OUTSIDE {
                    params.push((i, o));
                }
            }
        }
        let mut a = Alias { f, m, summaries, slots, leads, shared: OUTSIDE, params, loose, constants: vec![None; f.values.len()] };
        for x in f.blocks.iter().flat_map(|b| &b.insts) {
            if let Op::Int(_, n) = x.op {
                a.constants[x.results[0].index()] = Some(n);
            }
            if let Op::Call(c, args) = &x.op
                && a.summary(c, args.len()).fresh
                && let Some(r) = x.results.last().filter(|r| f.ty(**r).is_ptr()) {
                    a.leads[r.index()] = object();
                }
        }
        a.flow();
        a.share();
        a
    }

    fn summary(&self, c: &Callee, args: usize) -> Summary {
        let (mut s, signature) = match c {
            Callee::Known(g) => {
                let f = &self.m.functions[g.index()];
                let s = self.summaries.get(g.index()).cloned().flatten().unwrap_or_else(|| {
                    if f.is_defined() { Summary::unknown(args) } else { Summary::declared(f, self.m.target.hosted()) }
                });
                (s, &f.signature)
            }
            Callee::Pointer(_, s) => (Summary::unknown(args), &**s),
        };
        for (x, p) in s.params.iter_mut().zip(&signature.params) {
            // The call itself reads what it copies, and the callee knows only the copy.
            if p.facts.passing == Passing::Copy {
                *x = Through { reads: true, writes: false, keeps: false };
            }
        }
        s
    }

    /// Finds out what pointers lead to that are made of others.
    fn flow(&mut self) {
        let mut again = true;
        while std::mem::take(&mut again) {
            let mut add = |leads: &mut Vec<Objects>, v: Value, more: Objects| {
                let x = &mut leads[v.index()];
                again |= *x | more != *x;
                *x |= more;
            };
            for b in &self.f.blocks {
                for x in &b.insts {
                    let one = match &x.op {
                        Op::Address(a) => Some(self.of_base(a.base)),
                        Op::Offset(p, ..) | Op::Convert(Convert::Space, p, _) => Some(self.leads[p.index()]),
                        Op::Select(_, p, q) => Some(self.leads[p.index()] | self.leads[q.index()]),
                        // Null leads nowhere. Another number can be the address of a device.
                        Op::Int(_, 0) => Some(0),
                        _ => None,
                    };
                    // Each result can be a pointer: a call that can fail says first whether it has, and gives the pointer after that. One from
                    // `malloc` has its object already.
                    for r in x.results.iter().filter(|r| self.f.ty(**r).is_ptr()) {
                        let to = one.unwrap_or(if self.leads[r.index()] == 0 { OUTSIDE } else { 0 });
                        add(&mut self.leads, *r, to);
                    }
                }
                for t in b.end.targets() {
                    for (p, a) in self.f.blocks[t.block.index()].params.iter().zip(&t.args) {
                        if self.f.ty(*p).is_ptr() {
                            let more = self.leads[a.index()];
                            add(&mut self.leads, *p, more);
                        }
                    }
                }
            }
        }
    }
    fn of_base(&self, b: Base) -> Objects {
        match b {
            Base::Value(v) => self.leads[v.index()],
            Base::Slot(s) => self.slots[s.index()],
            Base::Data(_) => OUTSIDE,
        }
    }

    /// Finds out which objects others can know.
    fn share(&mut self) {
        let mut shared = OUTSIDE;
        for x in self.f.blocks.iter().flat_map(|b| &b.insts) {
            let mut give = |v: Value| shared |= self.leads[v.index()];
            match &x.op {
                Op::Store(v, ..) | Op::AtomicStore(v, ..) | Op::AtomicUpdate(_, _, v, _) | Op::Convert(Convert::PtrToInt, v, _) => give(*v),
                Op::AtomicExchange(_, a, b, ..) => [a, b].into_iter().for_each(|v| give(*v)),
                Op::Asm(a) => a.operands.iter().filter_map(|o| o.input).for_each(give),
                Op::Call(c, args) => {
                    let s = self.summary(c, args.len());
                    args.iter().zip(&s.params).filter(|a| a.1.keeps).for_each(|a| give(*a.0));
                }
                _ => {}
            }
        }
        self.shared = shared;
    }

    /// Whether others can know a slot.
    pub fn is_shared(&self, s: Slot) -> bool {
        self.slots[s.index()] & self.shared != 0
    }

    /// Whether pointers with these objects can lead to the same memory.
    fn meet(&self, a: Objects, b: Objects) -> bool {
        let wide = |a: Objects| if a & self.loose != 0 { a | self.loose } else { a };
        let (a, b) = (wide(a), wide(b));
        a & b != 0 || a & OUTSIDE != 0 && b & self.shared != 0 || b & OUTSIDE != 0 && a & self.shared != 0
    }

    /// Whether two places can have a byte in common.
    pub fn overlap(&self, a: Place, b: Place) -> bool {
        if a.at.base == b.at.base {
            let ends = |p: Place| p.bytes.map_or(i64::MAX, |n| p.at.offset as i64 + n as i64);
            return (a.at.offset as i64) < ends(b) && (b.at.offset as i64) < ends(a);
        }
        if let (Base::Data(d), Base::Data(e)) = (a.at.base, b.at.base) {
            return d == e;
        }
        self.meet(self.of_base(a.at.base), self.of_base(b.at.base))
    }

    /// Whether anything can write to a place at all.
    fn constant(&self, p: Place) -> bool {
        matches!(p.at.base, Base::Data(d) if !self.m.data[d.index()].writable)
    }

    /// Whether an operation can read from a place, and whether it can write there.
    pub fn touches(&self, op: &Op, p: Place) -> (bool, bool) {
        let at = |a: Address, bytes: Option<u32>| self.overlap(Place { at: a, bytes }, p);
        let size = |v: &Value| self.constants[v.index()].and_then(|n| u32::try_from(n).ok());
        let all = self.of_base(p.at.base) & (self.shared | self.loose) != 0;
        let (reads, writes) = match op {
            Op::Load(ty, a, _) => (at(*a, Some(ty.size())), false),
            Op::Store(v, a, _) => (false, at(*a, Some(self.f.ty(*v).size()))),
            Op::Copy { to, from, bytes, .. } => (at((*from).into(), size(bytes)), at((*to).into(), size(bytes))),
            Op::Fill { to, bytes, .. } => (false, at((*to).into(), size(bytes))),
            // They order what others see.
            Op::AtomicLoad(ty, a, _) => (all || at(*a, Some(ty.size())), all),
            Op::AtomicStore(v, a, _) | Op::AtomicUpdate(_, a, v, _) | Op::AtomicExchange(a, v, ..) => {
                let here = at(*a, Some(self.f.ty(*v).size()));
                (all || here, all || here)
            }
            Op::Fence(..) => (all, all),
            Op::Asm(a) if a.options.no_memory || a.options.pure => (false, false),
            Op::Asm(a) => (all, all && !a.options.read_only),
            Op::Call(c, args) => {
                let s = self.summary(c, args.len());
                let mut r = (s.reads && all, s.writes && all);
                for (a, t) in args.iter().zip(&s.params) {
                    if (t.reads || t.writes) && self.meet(self.leads[a.index()], self.of_base(p.at.base)) {
                        r = (r.0 || t.reads, r.1 || t.writes);
                    }
                }
                r
            }
            _ => (false, false),
        };
        (reads, writes && !self.constant(p))
    }

    /// Whether so many bytes can be read there at any time, whatever the program does.
    pub fn readable(&self, a: Address, bytes: u32) -> bool {
        match a.base {
            // The verifier lets nothing else be written.
            Base::Slot(_) | Base::Data(_) => true,
            Base::Value(v) => self.f.blocks[0].params.iter().zip(&self.f.signature.params).any(|(p, x)| *p == v && a.offset >= 0 && a.offset as u64 + bytes as u64 <= x.facts.bytes),
        }
    }

    /// What the function does to memory, for others.
    pub fn summarise(&self) -> Summary {
        let f = self.f;
        if f.attributes.naked || f.linkage == Linkage::Weak {
            // Its assembly finds the parameters in their registers, and says nothing about that.
            return Summary::unknown(f.signature.params.len());
        }
        let mut s = Summary { reads: false, writes: false, params: vec![Through::default(); f.signature.params.len()], fresh: false };
        let mine: Objects = self.slots.iter().fold(0, |a, b| a | b) & !OUTSIDE;
        let known: Objects = self.params.iter().fold(mine, |a, p| a | p.1);
        // What is reached through a set of objects.
        let mut touch = |to: Objects, reads: bool, writes: bool| {
            for (i, o) in &self.params {
                if to & o != 0 {
                    s.params[*i].reads |= reads;
                    s.params[*i].writes |= writes;
                }
            }
            // Memory from `malloc` that has been given away counts as outside, and so does what was
            // given to others.
            if to & !known != 0 || to & self.shared & !mine != 0 {
                s.reads |= reads;
                s.writes |= writes;
            }
        };
        for (b, x) in f.blocks.iter().flat_map(|b| b.insts.iter().map(move |x| (b, x))) {
            // What is written before the program stops does not matter to others; what is read does.
            let stops = matches!(b.end, End::Trap);
            let mut touch = |to: Objects, reads: bool, writes: bool| touch(to, reads, writes && !stops);
            match &x.op {
                Op::Load(_, a, _) => touch(self.of_base(a.base), !matches!(a.base, Base::Data(d) if !self.m.data[d.index()].writable), false),
                Op::Store(_, a, _) => touch(self.of_base(a.base), false, true),
                Op::Copy { to, from, .. } => {
                    touch(self.leads[from.index()], true, false);
                    touch(self.leads[to.index()], false, true);
                }
                Op::Fill { to, .. } => touch(self.leads[to.index()], false, true),
                Op::AtomicLoad(..) | Op::AtomicStore(..) | Op::AtomicUpdate(..) | Op::AtomicExchange(..) | Op::Fence(..) => {
                    let a = x.op.address().map_or(OUTSIDE, |a| self.of_base(a.base));
                    touch(OUTSIDE | a, true, true);
                }
                Op::Asm(a) if !a.options.no_memory && !a.options.pure => touch(OUTSIDE | self.shared, true, !a.options.read_only),
                Op::Call(c, args) => {
                    let g = self.summary(c, args.len());
                    if g.reads || g.writes {
                        touch(OUTSIDE | self.shared, g.reads, g.writes);
                    }
                    for (a, t) in args.iter().zip(&g.params) {
                        touch(self.leads[a.index()], t.reads, t.writes);
                    }
                }
                _ => {}
            }
        }
        // What is given to others or returned may be kept.
        let mut kept = self.shared;
        for b in &f.blocks {
            if let End::Return(v) = &b.end {
                v.iter().for_each(|v| kept |= self.leads[v.index()]);
            }
        }
        for (i, p) in f.signature.params.iter().enumerate() {
            match self.params.iter().find(|x| x.0 == i) {
                Some((_, o)) => s.params[i].keeps = kept & o != 0,
                // There was no object left for it.
                None if p.ty.is_ptr() => s.params[i] = Through { reads: s.reads, writes: s.writes, keeps: true },
                None => {}
            }
        }
        s
    }
}
