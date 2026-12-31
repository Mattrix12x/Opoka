//! One function as LLVM IR.

use super::*;
use opoka_lir::fold::mask;
use opoka_lir::{Address, Asm, Base, Binary, Callee, Compare, Convert, End, FloatCompare, Function, Loc, Op, Order, Overflowing, Unary, Update, Value};

/// Writes one function.
struct Writer<'u, 'm> {
    u: &'u mut Unit<'m>,
    f: &'m Function,
    out: String,
    /// Values that are written where they are used: numbers and addresses that never change.
    plain: Vec<Option<String>>,
    /// Results of comparisons that are there as an `i1` too, by the name of the value and `.b`.
    truth: Vec<bool>,
    /// Numbers for values that only LLVM needs.
    next: u32,
    at: Loc,
}

pub fn define<'m>(u: &mut Unit<'m>, f: &'m Function, out: &mut String) -> Answer<()> {
    let s = &f.signature;
    let params: Vec<String> = s.params.iter().zip(&f.blocks[0].params).map(|(p, v)| format!("{}{} %v{}", ty(p.ty), facts(p, false), v.0)).collect();
    let result = s.results.first().filter(|_| s.results.len() == 1).map_or(String::new(), |r| facts(r, true));
    let a = &f.attributes;
    // Without a system, nothing reads tables for unwinding, and no page guards the end of the stack. An
    // interrupt takes the stack as it is, so nothing may be behind its end.
    let hosted = u.m.target.hosted();
    let mut attributes = String::from(match hosted {
        // Windows has a function of its own for that, `__chkstk`, which LLVM calls by itself.
        true if u.m.target.is_windows() => "nounwind uwtable",
        true => "nounwind uwtable \"probe-stack\"=\"inline-asm\"",
        false => "nounwind",
    });
    let asm = !hosted || f.blocks.iter().flat_map(|b| &b.insts).any(|x| matches!(&x.op, Op::Asm(a) if !a.options.no_stack));
    for (is, text) in [(a.cold, " cold"), (a.never_returns, " noreturn"), (a.inline == Some(true), " alwaysinline"), (a.inline == Some(false) || a.naked, " noinline"), (a.naked, " naked"), (asm, " noredzone")] {
        if is {
            attributes.push_str(text);
        }
    }
    let features = super::features(u.m, u.told, &a.features);
    if !features.is_empty() {
        let _ = write!(attributes, " \"target-features\"=\"{features}\"");
    }
    if let Some(s) = &a.section {
        let _ = write!(attributes, " section {}", name(s));
    }
    if a.align != 0 {
        let _ = write!(attributes, " align {}", a.align);
    }
    let linkage = super::linkage(f.linkage);
    let place = u.places.enter(f);
    let _ = writeln!(out, "define {linkage}{result} {} @{}({}) {attributes}{place} {{", results(s), name(&f.name), params.join(", "));
    let mut w = Writer { u, f, out: String::new(), plain: vec![None; f.values.len()], truth: vec![false; f.values.len()], next: 0, at: Loc::default() };
    w.constants();
    // For each block, the ways into it: the label that they come from, and what they hand over.
    let mut ways: Vec<Vec<(String, &[Value])>> = vec![Vec::new(); f.blocks.len()];
    let label = |b: usize, k: usize| {
        let targets = f.blocks[b].end.targets();
        let to = targets[k].block;
        // LLVM knows ways by the block that they come from, so two from one block need blocks between.
        let twice = !targets[k].args.is_empty() && targets.iter().filter(|t| t.block == to).count() > 1;
        twice.then(|| format!("b{b}.{k}"))
    };
    for (b, block) in f.blocks.iter().enumerate() {
        for (k, t) in block.end.targets().into_iter().enumerate() {
            ways[t.block.index()].push((label(b, k).unwrap_or(format!("b{b}")), &t.args));
        }
    }
    for (b, block) in f.blocks.iter().enumerate() {
        let _ = writeln!(w.out, "b{b}:");
        if b == 0 {
            for (i, s) in f.slots.iter().enumerate() {
                let _ = writeln!(w.out, "  %s{i} = alloca [{} x i8], align {}", s.size, s.align.max(1));
            }
        } else {
            for (k, p) in block.params.iter().enumerate() {
                let from: Vec<String> = ways[b].iter().map(|(l, args)| format!("[ {}, %{l} ]", w.value(args[k]))).collect();
                if from.is_empty() {
                    // Nothing leads here.
                    let _ = writeln!(w.out, "  %v{} = freeze {} poison", p.0, ty(f.ty(*p)));
                } else {
                    let _ = writeln!(w.out, "  %v{} = phi {} {}", p.0, ty(f.ty(*p)), from.join(", "));
                }
            }
        }
        for x in &block.insts {
            w.at = x.at;
            w.inst(&x.op, &x.results)?;
        }
        w.at = block.at;
        let to = |k: usize| format!("label %{}", label(b, k).unwrap_or(format!("b{}", f.blocks[b].end.targets()[k].block.0)));
        w.end(&block.end, &to);
        for (k, t) in block.end.targets().into_iter().enumerate() {
            if let Some(l) = label(b, k) {
                let _ = writeln!(w.out, "{l}:\n  br label %b{}", t.block.0);
            }
        }
    }
    let text = w.out;
    let _ = writeln!(out, "{text}}}");
    Ok(())
}

impl Writer<'_, '_> {
    /// Finds the values that need no instruction.
    fn constants(&mut self) {
        for x in self.f.blocks.iter().flat_map(|b| &b.insts) {
            let text = match &x.op {
                Op::Int(t, n) => number(*t, *n),
                Op::Float(t, n) => float(*t, *n),
                Op::Func(g) => format!("@{}", name(&self.u.m.functions[g.index()].name)),
                Op::Address(Address { base: Base::Data(d), offset }) => {
                    let d = name(&self.u.m.data[d.index()].name);
                    if *offset == 0 { format!("@{d}") } else { format!("getelementptr (i8, ptr @{d}, i64 {offset})") }
                }
                Op::Address(Address { base: Base::Slot(s), offset: 0 }) => format!("%s{}", s.0),
                _ => continue,
            };
            self.plain[x.results[0].index()] = Some(text);
        }
    }
    fn value(&self, v: Value) -> String {
        self.plain[v.index()].clone().unwrap_or_else(|| format!("%v{}", v.0))
    }
    /// A value with its type in front.
    fn typed(&self, v: Value) -> String {
        format!("{} {}", ty(self.f.ty(v)), self.value(v))
    }
    fn fresh(&mut self) -> String {
        self.next += 1;
        format!("%t{}", self.next)
    }
    /// Writes an instruction.
    fn put(&mut self, text: &str) {
        let place = self.u.places.at(self.at, false);
        let _ = writeln!(self.out, "  {text}{place}");
    }
    fn put_call(&mut self, text: &str) {
        let place = self.u.places.at(self.at, true);
        let _ = writeln!(self.out, "  {text}{place}");
    }
    /// Calls an intrinsic: its name without `llvm.`, the types behind it, and the arguments.
    fn intrinsic(&mut self, result: Option<&str>, what: &str, over: &[Type], gives: &str, args: &[String]) {
        let name = format!("@llvm.{what}{}", over.iter().map(|t| format!(".{}", short(*t))).collect::<String>());
        // What the arguments are, without the values and what is said about one of them.
        let types: Vec<String> = args.iter().map(|a| type_of(a)).collect();
        self.u.needed.insert(format!("{gives} {name}({})", types.join(", ")));
        let call = format!("call {gives} {name}({})", args.join(", "));
        match result {
            Some(r) => self.put_call(&format!("{r} = {call}")),
            None => self.put_call(&call),
        }
    }
    /// A condition as an `i1`.
    fn condition(&mut self, c: Value) -> String {
        if self.truth[c.index()] {
            return format!("%v{}.b", c.0);
        }
        let (t, c) = (self.fresh(), self.typed(c));
        self.put(&format!("{t} = icmp ne {c}, 0"));
        t
    }
    /// An address as a pointer with its type in front.
    fn address(&mut self, a: &Address) -> String {
        let space = if let Base::Value(v) = a.base { ty(self.f.ty(v)) } else { "ptr".into() };
        let base = match a.base {
            Base::Value(v) => self.value(v),
            Base::Slot(s) => format!("%s{}", s.0),
            Base::Data(d) => {
                let d = name(&self.u.m.data[d.index()].name);
                return if a.offset == 0 { format!("ptr @{d}") } else { format!("ptr getelementptr (i8, ptr @{d}, i64 {})", a.offset) };
            }
        };
        if a.offset == 0 {
            return format!("{space} {base}");
        }
        let t = self.fresh();
        self.put(&format!("{t} = getelementptr i8, {space} {base}, i64 {}", a.offset));
        format!("{space} {t}")
    }

    fn inst(&mut self, op: &Op, results: &[Value]) -> Answer<()> {
        let of = |v: Value| self.f.ty(v);
        let r = results.first().map(|r| format!("%v{}", r.0)).unwrap_or_default();
        let t = results.first().map(|r| of(*r));
        let shown = t.map(ty).unwrap_or_default();
        if results.first().is_some_and(|r| self.plain[r.index()].is_some()) {
            return Ok(());
        }
        match op {
            Op::Int(..) | Op::Float(..) | Op::Func(_) => unreachable!("they are written where they are used"),
            Op::Address(a) => {
                let base = self.address(&Address { offset: 0, ..*a });
                self.put(&format!("{r} = getelementptr i8, {base}, i64 {}", a.offset));
            }
            Op::Offset(p, n, step) => {
                let what = if *step == 1 { "i8".into() } else { format!("[{step} x i8]") };
                let (p, n) = (self.typed(*p), self.typed(*n));
                self.put(&format!("{r} = getelementptr {what}, {p}, {n}"));
            }
            Op::Unary(o, a) => self.unary(&r, *o, *a),
            Op::Binary(o, a, b) => self.binary(&r, *o, *a, *b),
            // LLVM calls a function for it that only its own support library has, except on x86-64.
            Op::Overflowing(Overflowing::MulSigned, a, b) if of(*a) == Type::I128 && self.u.arch != Arch::X86_64 => self.wide_product(results, *a, *b),
            Op::Overflowing(o, a, b) => {
                use Overflowing::*;
                let what = match o {
                    AddSigned => "sadd",
                    AddUnsigned => "uadd",
                    SubSigned => "ssub",
                    SubUnsigned => "usub",
                    MulSigned => "smul",
                    MulUnsigned => "umul",
                };
                let (pair, args) = (self.fresh(), [self.typed(*a), self.typed(*b)]);
                let gives = format!("{{ {shown}, i1 }}");
                self.intrinsic(Some(&pair), &format!("{what}.with.overflow"), &[of(*a)], &gives, &args);
                self.put(&format!("{r} = extractvalue {gives} {pair}, 0"));
                self.put(&format!("%v{}.b = extractvalue {gives} {pair}, 1", results[1].0));
                self.put(&format!("%v{0} = zext i1 %v{0}.b to i8", results[1].0));
                self.truth[results[1].index()] = true;
            }
            Op::Compare(p, a, b) => {
                let what = match p {
                    Compare::Equal => "eq",
                    Compare::NotEqual => "ne",
                    Compare::LessSigned => "slt",
                    Compare::LessEqualSigned => "sle",
                    Compare::GreaterSigned => "sgt",
                    Compare::GreaterEqualSigned => "sge",
                    Compare::LessUnsigned => "ult",
                    Compare::LessEqualUnsigned => "ule",
                    Compare::GreaterUnsigned => "ugt",
                    Compare::GreaterEqualUnsigned => "uge",
                };
                let text = format!("icmp {what} {}, {}", self.typed(*a), self.value(*b));
                self.truth(results[0], &text, of(*a));
            }
            Op::FloatCompare(p, a, b) => {
                let what = match p {
                    FloatCompare::Equal => "oeq",
                    // It holds for a NaN too.
                    FloatCompare::NotEqual => "une",
                    FloatCompare::Less => "olt",
                    FloatCompare::LessEqual => "ole",
                    FloatCompare::Greater => "ogt",
                    FloatCompare::GreaterEqual => "oge",
                };
                let text = format!("fcmp {what} {}, {}", self.typed(*a), self.value(*b));
                self.truth(results[0], &text, of(*a));
            }
            Op::Select(c, a, b) => {
                let c = self.condition(*c);
                let (a, b) = (self.typed(*a), self.typed(*b));
                // Our optimiser makes a choice only where it knows nothing about which way is more likely. LLVM must not turn that
                // back into a branch: sorting takes twice as long then.
                let hint = self.u.places.list("unpredictable", String::new());
                self.put(&format!("{r} = select i1 {c}, {a}, {b}{hint}"));
            }
            Op::Convert(how, a, to) => {
                let what = match how {
                    Convert::Reduce => "trunc",
                    Convert::ExtendSigned => "sext",
                    Convert::ExtendUnsigned => "zext",
                    Convert::Promote => "fpext",
                    Convert::Demote => "fptrunc",
                    Convert::FromSigned => "sitofp",
                    Convert::FromUnsigned => "uitofp",
                    Convert::Bits => "bitcast",
                    Convert::PtrToInt => "ptrtoint",
                    Convert::IntToPtr => "inttoptr",
                    Convert::Space => "addrspacecast",
                    Convert::ToSigned | Convert::ToUnsigned => {
                        let what = if *how == Convert::ToSigned { "fptosi.sat" } else { "fptoui.sat" };
                        let arg = self.typed(*a);
                        self.intrinsic(Some(&r), what, &[*to, of(*a)], &shown, &[arg]);
                        return Ok(());
                    }
                };
                let a = self.typed(*a);
                self.put(&format!("{r} = {what} {a} to {shown}"));
            }
            Op::Load(t, a, how) => {
                let (a, data) = (self.address(a), matches!(a.base, Base::Data(_)));
                let mut more = String::new();
                if let Some((lo, hi)) = how.range
                    && t.is_int() && !(lo == 0 && hi == mask(*t)) {
                        more += &self.u.places.list("range", format!("{shown} {}, {shown} {}", number(*t, lo), number(*t, hi.wrapping_add(1) & mask(*t))));
                    }
                if how.constant {
                    more += &self.u.places.list("invariant.load", String::new());
                }
                // What nothing has written is `undef` in LLVM, which can be another number at each use.
                let written = how.written || how.constant || data;
                if written {
                    more += &self.u.places.list("noundef", String::new());
                }
                let to = if written { r.clone() } else { self.fresh() };
                self.put(&format!("{to} = load {}{shown}, {a}, align {}{more}", if how.volatile { "volatile " } else { "" }, how.align.max(1)));
                if !written {
                    self.put(&format!("{r} = freeze {shown} {to}"));
                }
            }
            Op::Store(v, a, how) => {
                let (a, v) = (self.address(a), self.typed(*v));
                self.put(&format!("store {}{v}, {a}, align {}", if how.volatile { "volatile " } else { "" }, how.align.max(1)));
            }
            Op::Copy { to, from, bytes, align, overlap } => {
                let with = |p: Value| format!("{} align {align} {}", ty(of(p)), self.value(p));
                let args = [with(*to), with(*from), self.typed(*bytes), "i1 false".into()];
                self.intrinsic(None, if *overlap { "memmove" } else { "memcpy" }, &[of(*to), of(*from), Type::I64], "void", &args);
            }
            Op::Fill { to, byte, bytes, align } => {
                let args = [format!("{} align {align} {}", ty(of(*to)), self.value(*to)), self.typed(*byte), self.typed(*bytes), "i1 false".into()];
                self.intrinsic(None, "memset", &[of(*to), Type::I64], "void", &args);
            }
            Op::AtomicLoad(t, a, o) => {
                let a = self.address(a);
                self.put(&format!("{r} = load atomic {shown}, {a} {}, align {}", order(*o), t.size()));
            }
            Op::AtomicStore(v, a, o) => {
                let (a, text) = (self.address(a), self.typed(*v));
                self.put(&format!("store atomic {text}, {a} {}, align {}", order(*o), of(*v).size()));
            }
            Op::AtomicUpdate(u, a, v, o) => {
                let what = match u {
                    Update::Swap => "xchg",
                    Update::Add => "add",
                    Update::Sub => "sub",
                    Update::And => "and",
                    Update::Or => "or",
                    Update::Xor => "xor",
                    Update::MinSigned => "min",
                    Update::MinUnsigned => "umin",
                    Update::MaxSigned => "max",
                    Update::MaxUnsigned => "umax",
                };
                let (a, t) = (self.address(a), of(*v));
                if t.is_ptr() && *u != Update::Swap {
                    // Numbers can be added to an address, but not to a pointer.
                    let (n, old, v) = (self.fresh(), self.fresh(), self.typed(*v));
                    self.put(&format!("{n} = ptrtoint {v} to i64"));
                    self.put(&format!("{old} = atomicrmw {what} {a}, i64 {n} {}, align 8", order(*o)));
                    self.put(&format!("{r} = inttoptr i64 {old} to {shown}"));
                } else {
                    let v = self.typed(*v);
                    self.put(&format!("{r} = atomicrmw {what} {a}, {v} {}, align {}", order(*o), t.size()));
                }
            }
            Op::AtomicExchange(a, old, new, yes, no) => {
                let (pair, a) = (self.fresh(), self.address(a));
                let (old, new) = (self.typed(*old), self.typed(*new));
                self.put(&format!("{pair} = cmpxchg {a}, {old}, {new} {} {}, align {}", order(*yes), order(*no), t.expect("it gives what was there").size()));
                self.put(&format!("{r} = extractvalue {{ {shown}, i1 }} {pair}, 0"));
            }
            Op::Fence(Order::Relaxed, _) => {}
            Op::Fence(o, signal) => self.put(&format!("fence {}{}", if *signal { "syncscope(\"singlethread\") " } else { "" }, order(*o))),
            Op::Pause => match self.u.arch {
                Arch::X86_64 => self.put_call("call void asm sideeffect \"pause\", \"~{memory}\"()"),
                Arch::Aarch64 => self.put_call("call void asm sideeffect \"yield\", \"~{memory}\"()"),
                // Nobody else runs.
                Arch::Wasm64 => {}
            },
            Op::Call(c, args) => {
                let (to, s) = match c {
                    Callee::Known(g) => {
                        let g = &self.u.m.functions[g.index()];
                        (format!("@{}", name(&g.name)), &g.signature)
                    }
                    Callee::Pointer(p, s) => (self.value(*p), &**s),
                };
                let args: Vec<String> = args.iter().zip(&s.params).map(|(a, p)| format!("{}{} {}", ty(p.ty), if s.c { facts(&of_c(p), false) } else { String::new() }, self.value(*a))).collect();
                let gives = super::results(s);
                let extend = s.results.first().filter(|_| s.c && s.results.len() == 1).map_or(String::new(), |p| facts(&of_c(p), true));
                let call = format!("call{extend} {gives}{} {to}({})", super::variadic(s), args.join(", "));
                match results {
                    [] if s.results.is_empty() => self.put_call(&call),
                    [_] => self.put_call(&format!("{r} = {call}")),
                    more => {
                        let all = self.fresh();
                        self.put_call(&format!("{all} = {call}"));
                        for (i, v) in more.iter().enumerate() {
                            self.put(&format!("%v{} = extractvalue {gives} {all}, {i}", v.0));
                        }
                    }
                }
            }
            Op::Splat(a, n) => {
                let (one, lane) = (self.fresh(), self.typed(*a));
                self.put(&format!("{one} = insertelement {shown} poison, {lane}, i32 0"));
                self.put(&format!("{r} = shufflevector {shown} {one}, {shown} poison, <{n} x i32> zeroinitializer"));
            }
            Op::Lane(a, i) => {
                let a = self.typed(*a);
                self.put(&format!("{r} = extractelement {a}, i32 {i}"));
            }
            Op::WithLane(a, i, b) => {
                let (a, b) = (self.typed(*a), self.typed(*b));
                self.put(&format!("{r} = insertelement {a}, {b}, i32 {i}"));
            }
            Op::Shuffle(a, b, picks) => {
                let (a, b) = (self.typed(*a), self.typed(*b));
                let picks: Vec<String> = picks.iter().map(|p| format!("i32 {p}")).collect();
                self.put(&format!("{r} = shufflevector {a}, {b}, <{} x i32> <{}>", picks.len(), picks.join(", ")));
            }
            Op::Asm(a) => self.asm(a, results)?,
        }
        Ok(())
    }

    /// The product of two numbers of 128 bits with a sign, and whether it is too large: the product of what they
    /// are without their signs is, or it does not leave room for the sign.
    fn wide_product(&mut self, results: &[Value], a: Value, b: Value) {
        let (x, y) = (self.value(a), self.value(b));
        self.put(&format!("%v{} = mul i128 {x}, {y}", results[0].0));
        let size = |w: &mut Self, v: Value| {
            let (r, v) = (w.fresh(), w.typed(v));
            w.intrinsic(Some(&r), "abs", &[Type::I128], "i128", &[v, "i1 false".into()]);
            format!("i128 {r}")
        };
        let (p, q, pair) = (size(self, a), size(self, b), self.fresh());
        self.intrinsic(Some(&pair), "umul.with.overflow", &[Type::I128], "{ i128, i1 }", &[p, q]);
        let [product, large, signs, negative, most, above] = [self.fresh(), self.fresh(), self.fresh(), self.fresh(), self.fresh(), self.fresh()];
        self.put(&format!("{product} = extractvalue {{ i128, i1 }} {pair}, 0"));
        self.put(&format!("{large} = extractvalue {{ i128, i1 }} {pair}, 1"));
        self.put(&format!("{signs} = xor i128 {x}, {y}"));
        self.put(&format!("{negative} = icmp slt i128 {signs}, 0"));
        self.put(&format!("{most} = select i1 {negative}, i128 {}, i128 {}", 1u128 << 127, (1u128 << 127) - 1));
        self.put(&format!("{above} = icmp ugt i128 {product}, {most}"));
        self.put(&format!("%v{}.b = or i1 {large}, {above}", results[1].0));
        self.put(&format!("%v{0} = zext i1 %v{0}.b to i8", results[1].0));
        self.truth[results[1].index()] = true;
    }

    /// The result of a comparison, as an `i1` and as what LIR says that it is.
    fn truth(&mut self, r: Value, text: &str, of: Type) {
        self.put(&format!("%v{}.b = {text}", r.0));
        match (of, self.f.ty(r)) {
            (Type::Vector(_, n), t @ Type::Vector(..)) => self.put(&format!("%v{0} = sext <{n} x i1> %v{0}.b to {1}", r.0, ty(t))),
            _ => {
                self.put(&format!("%v{0} = zext i1 %v{0}.b to i8", r.0));
                self.truth[r.index()] = true;
            }
        }
    }

    fn unary(&mut self, r: &str, o: Unary, a: Value) {
        let (t, arg) = (self.f.ty(a), self.typed(a));
        let shown = ty(t);
        let what = match o {
            Unary::Neg => return self.put(&format!("{r} = sub {shown} {}, {}", all(t, 0), self.value(a))),
            Unary::Not => return self.put(&format!("{r} = xor {arg}, {}", all(t, mask(t.lane())))),
            Unary::FloatNeg => return self.put(&format!("{r} = fneg {arg}")),
            // A byte has no other order.
            Unary::SwapBytes if t == Type::I8 => return self.put(&format!("{r} = add {arg}, 0")),
            Unary::LeadingZeros | Unary::TrailingZeros => {
                let what = if o == Unary::LeadingZeros { "ctlz" } else { "cttz" };
                return self.intrinsic(Some(r), what, &[t], &shown, &[arg, "i1 false".into()]);
            }
            Unary::CountOnes => "ctpop",
            Unary::SwapBytes => "bswap",
            Unary::ReverseBits => "bitreverse",
            Unary::FloatAbs => "fabs",
            Unary::Sqrt => "sqrt",
            Unary::Floor => "floor",
            Unary::Ceil => "ceil",
            Unary::Truncate => "trunc",
            Unary::Nearest => "roundeven",
        };
        self.intrinsic(Some(r), what, &[t], &shown, &[arg]);
    }

    fn binary(&mut self, r: &str, o: Binary, a: Value, b: Value) {
        let (t, x, y) = (self.f.ty(a), self.typed(a), self.value(b));
        let what = match o {
            Binary::Add => "add",
            Binary::Sub => "sub",
            Binary::Mul => "mul",
            Binary::DivSigned => "sdiv",
            Binary::DivUnsigned => "udiv",
            Binary::RemSigned => "srem",
            Binary::RemUnsigned => "urem",
            Binary::And => "and",
            Binary::Or => "or",
            Binary::Xor => "xor",
            Binary::FloatAdd => "fadd",
            Binary::FloatSub => "fsub",
            Binary::FloatMul => "fmul",
            Binary::FloatDiv => "fdiv",
            Binary::FloatRem => "frem",
            Binary::Shl | Binary::ShrSigned | Binary::ShrUnsigned => {
                let what = match o {
                    Binary::Shl => "shl",
                    Binary::ShrSigned => "ashr",
                    _ => "lshr",
                };
                let (n, by) = (self.fresh(), self.typed(b));
                self.put(&format!("{n} = and {by}, {}", all(t, t.lane().bits() as u128 - 1)));
                return self.put(&format!("{r} = {what} {x}, {n}"));
            }
            Binary::MinSigned | Binary::MinUnsigned | Binary::MaxSigned | Binary::MaxUnsigned | Binary::CopySign => {
                let what = match o {
                    Binary::MinSigned => "smin",
                    Binary::MinUnsigned => "umin",
                    Binary::MaxSigned => "smax",
                    Binary::MaxUnsigned => "umax",
                    _ => "copysign",
                };
                let y = self.typed(b);
                return self.intrinsic(Some(r), what, &[t], &ty(t), &[x, y]);
            }
        };
        self.put(&format!("{r} = {what} {x}, {y}"));
    }

    /// A block of assembly. `opoka-asm` has given its operands registers, which are written here as
    /// constraints.
    fn asm(&mut self, a: &Asm, results: &[Value]) -> Answer<()> {
        let types: Vec<Option<Type>> = a.operands.iter().map(|o| o.output.or(o.input.map(|v| self.f.ty(v)))).collect();
        let m = self.u.m;
        let plan = opoka_asm::plan(self.u.arch, a, &types, &|s| m.name_of(s).into()).map_err(|w| format!("this assembly cannot be used: {}", w.what))?;
        self.u.named.extend(a.symbols().map(|s| m.name_of(s).to_string()));
        let register = |i: usize| plan.constraint(i, types[i]).expect("a value has a register");
        let (mut gives, mut inputs, mut args) = (Vec::new(), Vec::new(), Vec::new());
        for (i, o) in a.operands.iter().enumerate() {
            if let Some(t) = o.output {
                gives.push((format!("={}{}", if o.late || o.input.is_some() { "" } else { "&" }, register(i)), ty(t)));
            }
        }
        let mut tied = 0;
        for (i, o) in a.operands.iter().enumerate() {
            if let Some(v) = o.input {
                // An operand that is read and written is in one register.
                inputs.push(if o.output.is_some() { tied.to_string() } else { register(i) });
                args.push(self.typed(v));
            }
            tied += o.output.is_some() as usize;
        }
        let mut constraints: Vec<String> = gives.iter().map(|g| g.0.clone()).chain(inputs).collect();
        constraints.extend((0..a.operands.len()).filter(|i| a.operands[*i].input.is_none() && a.operands[*i].output.is_none()).filter_map(|i| Some(format!("~{}", plan.constraint(i, None)?))));
        let o = &a.options;
        if !o.no_memory {
            constraints.push("~{memory}".into());
        }
        if !o.keeps_flags {
            constraints.extend(match self.u.arch {
                Arch::X86_64 => ["~{dirflag}", "~{fpsr}", "~{flags}"].map(String::from).to_vec(),
                Arch::Aarch64 => vec!["~{cc}".into()],
                Arch::Wasm64 => Vec::new(),
            });
        }
        let result = match &gives[..] {
            [] => "void".into(),
            [one] => one.1.clone(),
            more => format!("{{ {} }}", more.iter().map(|g| g.1.clone()).collect::<Vec<_>>().join(", ")),
        };
        // `$` starts an operand in LLVM's templates.
        let text = bytes(plan.text.replace('$', "$$").as_bytes());
        let how = format!("{}{}", if o.pure { "" } else { "sideeffect " }, if self.u.arch == Arch::X86_64 { "inteldialect " } else { "" });
        let call = format!("call {result} asm {how}\"{text}\", \"{}\"({})", constraints.join(","), args.join(", "));
        match results {
            [] => self.put_call(&call),
            [r] => self.put_call(&format!("%v{} = {call}", r.0)),
            more => {
                let all = self.fresh();
                self.put_call(&format!("{all} = {call}"));
                for (i, v) in more.iter().enumerate() {
                    self.put(&format!("%v{} = extractvalue {result} {all}, {i}", v.0));
                }
            }
        }
        Ok(())
    }

    fn end(&mut self, end: &End, to: &dyn Fn(usize) -> String) {
        match end {
            End::Jump(_) => self.put(&format!("br {}", to(0))),
            End::Branch(c, _, _, likely) => {
                let c = self.condition(*c);
                let weights = self.u.places.weights(*likely);
                self.put(&format!("br i1 {c}, {}, {}{weights}", to(0), to(1)));
            }
            End::Switch(v, cases, _) => {
                let t = self.f.ty(*v);
                let list: Vec<String> = cases.iter().enumerate().map(|(k, c)| format!("{} {}, {}", ty(t), number(t, c.0), to(k))).collect();
                let v = self.typed(*v);
                self.put(&format!("switch {v}, {} [ {} ]", to(cases.len()), list.join(" ")));
            }
            End::Return(v) => match &v[..] {
                [] => self.put("ret void"),
                [v] => {
                    let v = self.typed(*v);
                    self.put(&format!("ret {v}"));
                }
                more => {
                    let gives = super::results(&self.f.signature);
                    let mut all = String::from("poison");
                    for (i, v) in more.iter().enumerate() {
                        let (n, v) = (self.fresh(), self.typed(*v));
                        self.put(&format!("{n} = insertvalue {gives} {all}, {v}, {i}"));
                        all = n;
                    }
                    self.put(&format!("ret {gives} {all}"));
                }
            },
            End::Trap => {
                self.intrinsic(None, "trap", &[], "void", &[]);
                self.put("unreachable");
            }
            End::Unreachable => self.put("unreachable"),
        }
    }
}

/// The type of an argument, without its value and without what is said about its alignment.
fn type_of(arg: &str) -> String {
    let arg = arg.split(" align ").next().unwrap_or(arg);
    match arg {
        a if a.starts_with('<') => format!("{}>", a.split('>').next().unwrap_or(a)),
        a if a.starts_with("ptr addrspace") => a.split(')').next().unwrap_or(a).to_string() + ")",
        a => a.split(' ').next().unwrap_or(a).to_string(),
    }
}

fn number(t: Type, n: u128) -> String {
    match t {
        Type::Ptr(_) if n == 0 => "null".into(),
        Type::Ptr(_) => format!("inttoptr (i64 {} to {})", n as u64, ty(t)),
        _ => n.to_string(),
    }
}
/// The same number in each lane.
fn all(t: Type, n: u128) -> String {
    match t {
        Type::Vector(l, count) => format!("<{}>", vec![format!("{} {n}", ty(l.of())); count as usize].join(", ")),
        _ => n.to_string(),
    }
}
/// A float by its bits. LLVM writes one of 32 bits as the same number with 64.
fn float(t: Type, bits: u64) -> String {
    if t == Type::F64 {
        return format!("0x{bits:016X}");
    }
    let b = bits as u32;
    let (sign, exponent, fraction) = (((b >> 31) as u64) << 63, b >> 23 & 0xff, (b & 0x7f_ffff) as u64);
    let wide = if exponent == 0xff {
        // The bits of a NaN are kept, which a conversion would not promise.
        sign | 0x7ff << 52 | fraction << 29
    } else {
        (f32::from_bits(b) as f64).to_bits()
    };
    format!("0x{wide:016X}")
}

fn order(o: Order) -> &'static str {
    match o {
        Order::Relaxed => "monotonic",
        Order::Acquire => "acquire",
        Order::Release => "release",
        Order::AcquireRelease => "acq_rel",
        Order::Sequential => "seq_cst",
    }
}
