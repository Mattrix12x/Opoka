//! What a header declares, as a module of Opoka.

use crate::header::{key, standard, Constant, Enumeration, Field, Func, Header, Meaning, Record, Variable};
use crate::names::{camel, snake, upper, Names};
use crate::types::{Function, C};
use crate::Job;
use opoka_target::{Arch, System};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// Why something has no declaration in Opoka.
type Shown = Result<String, String>;

pub struct Writer<'h> {
    job: &'h Job,
    header: &'h Header,
    names: Names,
    /// The names that C's own namespaces keep apart: functions, constants and statics.
    others: Names,
    types: Vec<String>,
    constants: Vec<String>,
    foreign: Vec<String>,
    started: HashSet<String>,
    /// Structs of which only the size is known, because something in them has no type in Opoka.
    bytes: HashSet<String>,
    uses: BTreeSet<&'static str>,
    pub left_out: BTreeMap<String, Vec<String>>,
    /// How C lays out what has been written.
    pub laid_out: Vec<Laid>,
    /// Functions in C that stand for those whose bodies are in the header.
    pub wrappers: Vec<String>,
}

/// A struct or a union by its name in Opoka, and the offsets of its parts in bytes.
pub struct Laid {
    pub name: String,
    pub size: u64,
    pub align: u64,
    pub parts: Vec<(String, u64)>,
}

/// A part of a struct, with its place in bytes.
struct Part {
    name: String,
    ty: String,
    offset: u64,
    size: u64,
    align: u64,
}

/// What other parts of a struct leave free for bit-fields, in bytes, and whether a number may stand there that is not
/// aligned.
struct Room {
    from: u64,
    limit: u64,
    loose: bool,
}

fn up(n: u64, align: u64) -> u64 {
    n.div_ceil(align) * align
}

const NO_VALUE: &str = "they are macros that stand for no value";

impl<'h> Writer<'h> {
    pub fn new(job: &'h Job, header: &'h Header) -> Writer<'h> {
        let mut names = Names::of_types();
        // What every module can name without an import, and what this one imports.
        names.reserve(&[
            "Box", "Clone", "CStr", "Copy", "Default", "Drop", "Eq", "Fn", "FnMut", "FnOnce", "Format", "Hash", "Iterator", "Option", "Ord", "PartialEq", "PartialOrd", "Ptr", "PtrMut", "Result", "Send", "Span", "SpanMut",
            "String", "Sync", "Vec",
        ]);
        Writer {
            job,
            header,
            names,
            others: Names::default(),
            types: Vec::new(),
            constants: Vec::new(),
            foreign: Vec::new(),
            started: HashSet::new(),
            bytes: HashSet::new(),
            uses: BTreeSet::new(),
            left_out: BTreeMap::new(),
            laid_out: Vec::new(),
            wrappers: Vec::new(),
        }
    }

    /// The whole module.
    pub fn write(&mut self) -> String {
        let h = self.header;
        for e in h.enums.iter().filter(|e| e.constants.iter().any(|c| self.header.takes(self.job, &c.0, &e.place.file))) {
            self.enumeration(e);
        }
        // The name of a struct is that of its tag here, or of the typedef that gives it one.
        for t in h.typedefs.iter().filter(|t| self.header.takes(self.job, &t.name, &t.place.file)) {
            let _ = self.named(&t.name, false);
        }
        for r in h.records.iter().filter(|r| r.complete && !r.key.starts_with('@')) {
            if self.header.takes(self.job, r.key.split_once(' ').map_or("", |x| x.1), &r.place.file) {
                let _ = self.record(&r.key);
            }
        }
        // C takes a macro before a function that has the same name.
        let covered: HashSet<&str> = h.macros.iter().filter(|m| matches!(m.means, Meaning::Name(_))).map(|m| m.name.as_str()).collect();
        for f in h.functions.iter().filter(|f| !covered.contains(f.name.as_str())) {
            if self.header.takes(self.job, &f.name, &f.place.file) && self.started.insert(format!("fn {}", f.name)) {
                match self.function(f, &f.name) {
                    Ok(text) => self.foreign.push(text),
                    Err(why) => self.leave_out(&f.name, why),
                }
            }
        }
        for v in h.variables.iter().filter(|v| !covered.contains(v.name.as_str())) {
            if self.header.takes(self.job, &v.name, &v.place.file) && self.started.insert(format!("var {}", v.name)) {
                match self.variable(v, &v.name) {
                    Ok(text) => self.foreign.push(text),
                    Err(why) => self.leave_out(&v.name, why),
                }
            }
        }
        // Some headers have a macro for each constant of an enum too.
        let there: HashSet<&str> = h.enums.iter().flat_map(|e| &e.constants).map(|c| c.0.as_str()).collect();
        for m in h.macros.iter().filter(|m| self.header.takes(self.job, &m.name, &m.file) && !m.body.is_empty() && m.body != m.name && !there.contains(m.name.as_str())) {
            // Such names belong to the header itself.
            let hidden = m.name.starts_with('_') || h.functions.iter().any(|f| f.name == m.name);
            let made = match &m.means {
                Meaning::Value(v) => self.constant(&m.name, v).map(|text| self.constants.push(text)),
                // `#define old_name new_name`
                Meaning::Name(name) => {
                    let f = h.functions.iter().find(|f| f.name == *name).map(|f| self.function(f, &m.name));
                    let made = f.or_else(|| h.variables.iter().find(|v| v.name == *name).map(|v| self.variable(v, &m.name)));
                    made.unwrap_or(Err(NO_VALUE.into())).map(|text| self.foreign.push(text))
                }
                Meaning::Nothing if !hidden => Err(if m.has_parameters { "they are macros with parameters" } else { NO_VALUE }.into()),
                Meaning::Nothing | Meaning::Type => Ok(()),
            };
            if let Err(why) = made {
                self.leave_out(&m.name, why);
            }
        }
        let shown: Vec<&str> = self.job.headers.iter().map(|h| h.rsplit('/').next().unwrap_or(h)).collect();
        let mut out = format!("//! The declarations of `{}`, made by `opc bind`. What is changed here is lost when they are made again.\n\n", shown.join("`, `"));
        out += &self.uses.iter().map(|u| format!("use {u};\n")).collect::<String>();
        for part in [&self.types, &self.constants] {
            out += &part.iter().map(|t| format!("\n{t}\n")).collect::<String>();
        }
        if !self.foreign.is_empty() {
            out += &format!("\nextern \"c\" {{\n{}\n}}\n", self.foreign.join("\n\n"));
        }
        out
    }

    fn leave_out(&mut self, name: &str, why: String) {
        self.left_out.entry(why).or_default().push(name.into());
    }

    // ---- types ----

    fn resolved(&self, t: &C) -> C {
        self.header.resolved(t)
    }

    /// The size and the alignment of a value.
    fn size(&self, t: &C) -> Option<(u64, u64)> {
        let plain = |n: u64| Some((n, n));
        match self.resolved(t) {
            C::Number(n) => plain(self.width(n)?),
            C::Pointer { .. } => plain(8),
            C::Array(e, n) => self.size(&e).map(|(size, align)| (size * n.unwrap_or(0), align)),
            C::Named(n) => match standard(&n) {
                Some(s) => plain(self.width(s)?),
                None if n.starts_with("enum ") => self.size(&under(self.header.enumeration(&key(&n))?)),
                None => {
                    let l = self.header.record(&key(&n))?.layout.as_ref()?;
                    Some((l.size, l.align))
                }
            },
            C::Void | C::Function(_) | C::Other(_) => None,
        }
    }
    fn width(&self, number: &str) -> Option<u64> {
        let windows = self.job.target.system == System::Windows;
        Some(match number {
            "bool" | "c.Char" | "c.SChar" | "c.UChar" | "i8" | "u8" => 1,
            "c.Short" | "c.UShort" | "i16" | "u16" => 2,
            "c.Int" | "c.UInt" | "i32" | "u32" | "f32" => 4,
            "c.WChar" => if windows { 2 } else { 4 },
            "c.Long" | "c.ULong" => if windows { 4 } else { 8 },
            "c.LongLong" | "c.ULongLong" | "i64" | "u64" | "f64" | "isize" | "usize" => 8,
            "i128" | "u128" => 16,
            _ => return None,
        })
    }

    fn number(&mut self, n: &'static str) -> String {
        if n.starts_with("c.") {
            self.uses.insert("core.c");
        }
        n.into()
    }

    /// A type as Opoka writes it. `behind` says that it is behind a pointer or in an array.
    fn show(&mut self, t: &C, behind: bool) -> Shown {
        let end = self.resolved(t);
        if behind && matches!(end, C::Number("c.Char" | "c.UChar")) {
            // The bytes of a text are `u8` here, whether they have a sign in C or not.
            return Ok("u8".into());
        }
        match t {
            C::Void if behind => Ok(self.number("c.Void")),
            C::Void => Err("they have something of the type `void`".into()),
            C::Number(n) => Ok(self.number(n)),
            C::Named(n) => self.named(n, behind),
            C::Pointer { to, fixed } => {
                if let C::Function(f) = self.resolved(to) {
                    return Ok(match self.callback(&f) {
                        Ok(f) => format!("Option[{f}]"),
                        // It is an address still.
                        Err(_) => {
                            self.uses.extend(["core.c", "core.ptr.Ptr"]);
                            "Ptr[c.Void]".into()
                        }
                    });
                }
                let inside = self.show(to, true).unwrap_or_else(|_| self.number("c.Void"));
                let pointer = if *fixed { "Ptr" } else { "PtrMut" };
                self.uses.insert(if *fixed { "core.ptr.Ptr" } else { "core.ptr.PtrMut" });
                Ok(format!("{pointer}[{inside}]"))
            }
            C::Array(e, n) => Ok(format!("[{}; {}]", self.show(e, true)?, n.unwrap_or(0))),
            C::Function(_) => Err("they have a function that is no pointer".into()),
            C::Other(t) => Err(format!("Opoka has no type like `{t}`")),
        }
    }

    fn callback(&mut self, f: &Function) -> Shown {
        if f.variadic {
            return Err("a variadic callback".into());
        }
        let params = f.params.iter().map(|p| self.value(p)).collect::<Result<Vec<_>, _>>()?;
        let ret = if f.ret == C::Void { String::new() } else { format!(" -> {}", self.value(&f.ret)?) };
        Ok(format!("extern \"c\" fn({}) effects [{}]{ret}", params.join(", "), self.job.effects))
    }

    /// Whether a type is what `va_start` fills, by any of its names.
    fn is_list(&self, t: &C) -> bool {
        match t {
            C::Named(n) => matches!(n.as_str(), "__builtin_va_list" | "struct __va_list" | "struct __va_list_tag") || self.header.typedef(n).is_some_and(|d| self.is_list(&d.ty)),
            C::Pointer { to, .. } | C::Array(to, _) => self.is_list(to),
            _ => false,
        }
    }

    /// The type of something that is passed or returned.
    fn value(&mut self, t: &C) -> Shown {
        if self.is_list(t) {
            return Err("they take a `va_list`, which only C can make".into());
        }
        let shown = self.show(t, false)?;
        if let C::Named(n) = self.resolved(t)
            && self.bytes.contains(&key(&n)) {
                return Err(format!("`{}` has parts that Opoka has no type for", n.trim_start_matches("struct ").trim_start_matches("union ")));
            }
        Ok(shown)
    }

    fn named(&mut self, name: &str, behind: bool) -> Shown {
        if let Some(s) = standard(name) {
            return Ok(self.number(s));
        }
        if name.starts_with("struct ") || name.starts_with("union ") {
            return self.record(&key(name));
        }
        if name.starts_with("enum ") {
            let e = self.header.enumeration(&key(name)).ok_or_else(|| format!("`{name}` is not declared"))?;
            return Ok(self.enumeration(e));
        }
        let Some(d) = self.header.typedef(name) else { return Err(format!("Opoka has no type like `{name}`")) };
        // Of a struct and the name that a typedef gives it, only one is needed. Names that begin so are the header's own.
        let is_tag = matches!(&d.ty, C::Named(n) if n.contains(' '));
        if is_tag || name.starts_with("__") || self.resolved(&d.ty) == C::Void {
            return self.show(&d.ty, behind);
        }
        if let C::Other(t) = self.resolved(&d.ty) {
            return Err(format!("Opoka has no type like `{t}`"));
        }
        let given = self.names.get(name, || camel(name));
        if self.started.insert(name.into()) {
            match self.show(&d.ty, false) {
                Ok(t) => self.types.push(format!("pub type {given} = {t};")),
                Err(e) => {
                    self.started.remove(name);
                    return Err(e);
                }
            }
        }
        Ok(given)
    }

    /// The name that C code uses most: that of a typedef, if there is one.
    fn wish(&self, key: &str) -> String {
        let named = self.header.typedefs.iter().find(|t| t.ty == C::Named(key.into()) && !t.name.starts_with("__"));
        named.map_or_else(|| camel(key.split_once(' ').map_or("nameless", |x| x.1)), |t| camel(&t.name))
    }

    // ---- enums ----

    /// A type of numbers and its constants: C lets such a variable have any value.
    fn enumeration(&mut self, e: &Enumeration) -> String {
        let under = under(e);
        let under = self.show(&under, false).unwrap_or_else(|_| "c.Int".into());
        let nameless = e.key.starts_with('@');
        let wish = self.wish(&e.key);
        let name = if nameless { under.clone() } else { self.names.get(&e.key, || wish) };
        if self.started.insert(e.key.clone()) {
            let mut text = if nameless { String::new() } else { format!("pub type {name} = {under};\n") };
            for (c, value) in &e.constants {
                let c = self.others.get(&format!("const {c}"), || upper(c));
                text += &format!("\npub const {c}: {name} = {value};\n");
            }
            self.types.push(text);
        }
        name
    }

    // ---- structs and unions ----

    fn record(&mut self, key: &str) -> Shown {
        let r = self.header.record(key).ok_or_else(|| format!("`{key}` is not declared"))?;
        let wish = self.wish(key);
        let name = self.names.get(key, || wish);
        if self.started.insert(key.into()) {
            let text = match r.layout.as_ref().filter(|_| r.complete) {
                Some(l) => match self.parts(r, &name) {
                    Ok(parts) => {
                        let places = parts.iter().map(|p| (p.name.clone(), p.offset)).collect();
                        self.laid_out.push(Laid { name: name.clone(), size: l.size, align: l.align, parts: places });
                        written(&name, r.is_union, parts, l.size, l.align)
                    }
                    Err(why) => {
                        self.bytes.insert(key.into());
                        format!("/// Only its size is known here: {why}.\n@align({})\n@derive(Copy, Clone, Default)\npub struct {name} {{\n    bytes: [u8; {}],\n}}", l.align, l.size)
                    }
                },
                None => format!("/// The header does not say what is in it, so there are only pointers to it.\npub struct {name} {{\n    _private: [u8; 0],\n}}"),
            };
            self.types.push(text);
        }
        Ok(name)
    }

    fn parts(&mut self, r: &'h Record, owner: &str) -> Result<Vec<Part>, String> {
        let l = r.layout.as_ref().expect("the caller has looked");
        if l.offsets.len() != r.fields.len() {
            return Err("Clang describes its layout in another way".into());
        }
        let mut taken = Names::default();
        let mut parts: Vec<Part> = Vec::new();
        let (mut i, mut nameless, mut units) = (0, 0, 0);
        while i < r.fields.len() {
            let f = &r.fields[i];
            if f.bits.is_some() {
                // Bit-fields that follow one another. In a union, each one is alone.
                let end = if r.is_union { i + 1 } else { (i..r.fields.len()).find(|&j| r.fields[j].bits.is_none()).unwrap_or(r.fields.len()) };
                let before = parts.last().filter(|_| !r.is_union).map_or(0, |p| p.offset + p.size);
                let limit = if r.is_union { l.size } else { l.offsets.get(end).map_or(l.size, |o| o / 8) };
                // A number that is not aligned makes the struct a packed one. That changes how a small one travels, in
                // registers or in memory, unless something else in it is not aligned either.
                let askew = |(f, offset): (&Field, &u64)| f.bits.is_none() && self.size(&f.ty).is_some_and(|(_, align)| offset / 8 % align != 0);
                let loose = !r.is_union && (l.size > 16 || self.job.target.arch == Arch::Aarch64 || r.fields.iter().zip(&l.offsets).any(askew));
                self.bit_fields(owner, &r.fields[i..end], &l.offsets[i..end], Room { from: before, limit, loose }, &mut parts, &mut units);
                i = end;
                continue;
            }
            let name = if f.name.is_empty() {
                nameless += 1;
                format!("part{nameless}")
            } else {
                snake(&f.name)
            };
            // A type without a name gets one from here.
            let mut t = &f.ty;
            while let C::Array(x, _) | C::Pointer { to: x, .. } = t {
                t = x;
            }
            if let C::Named(n) = t
                && key(n).starts_with('@') {
                    self.names.get(&key(n), || camel(&format!("{owner}{}", camel(&name))));
                }
            let ty = self.show(&f.ty, false)?;
            let (size, align) = self.size(&f.ty).ok_or("the size of a part is not known")?;
            parts.push(Part { name: taken.get(&format!("{i}"), || name), ty, offset: l.offsets[i] / 8, size, align });
            i += 1;
        }
        // ARM's rules for parameters tell an alignment that a part has from one that the whole was given. Here only the
        // whole can be given one, so a part without bytes brings it in.
        let own = parts.iter().map(|p| p.align).max().unwrap_or(1);
        let of_parts = if r.aligned { r.fields.iter().filter_map(|f| f.align).max().unwrap_or(1) } else { l.align };
        if of_parts >= 16 && own < 16 {
            parts.insert(0, Part { name: "_align".into(), ty: "[u128; 0]".into(), offset: 0, size: 0, align: 16 });
        }
        Ok(parts)
    }

    /// Bit-fields as structs with a bit layout, each in one number.
    fn bit_fields(&mut self, owner: &str, fields: &[Field], offsets: &[u64], room: Room, parts: &mut Vec<Part>, units: &mut usize) {
        // Those without a name, or without a bit, only leave a gap.
        let mut list: Vec<(&Field, u64, u64)> = fields.iter().zip(offsets).filter(|(f, _)| !f.name.is_empty()).map(|(f, o)| (f, *o, f.bits.unwrap_or(0))).collect();
        list.sort_by_key(|x| x.1);
        let (Some(first), Some(end)) = (list.first().map(|x| x.1), list.iter().map(|x| x.1 + x.2).max()) else { return };
        let bits: Vec<(u64, u64)> = list.iter().map(|x| (x.1, x.2)).collect();
        let limits = (room.from * 8, room.limit * 8);
        let groups = groups(&bits, limits, false).or_else(|| if room.loose { groups(&bits, limits, true) } else { None });
        let mut suffix = || {
            *units += 1;
            if *units == 1 { String::new() } else { units.to_string() }
        };
        let Some(groups) = groups else {
            // They lie across the borders of all numbers.
            let (start, end) = (first / 8, end.div_ceil(8));
            parts.push(Part { name: format!("bits{}", suffix()), ty: format!("[u8; {}]", end - start), offset: start, size: end - start, align: 1 });
            return;
        };
        let mut rest = &list[..];
        for (n, start, bits) in groups {
            let suffix = suffix();
            let (mut text, mut at, mut taken) = (String::new(), start, Names::default());
            let gap = |at: u64, to: u64| if to > at { format!("    _: u{},\n", to - at) } else { String::new() };
            for (f, offset, width) in &rest[..n] {
                text += &gap(at, *offset);
                let name = taken.get(&f.name, || snake(&f.name));
                text += &format!("    pub {name}: {},\n", self.bits(&f.ty, *width));
                at = offset + width;
            }
            text += &gap(at, start + bits);
            let name = self.names.get(&format!("bits {owner} {suffix}"), || camel(&format!("{owner}Bits{suffix}")));
            self.types.push(format!("@layout(bits(u{bits}))\n@derive(Copy, Clone, Default)\npub struct {name} {{\n{text}}}"));
            parts.push(Part { name: format!("bits{suffix}"), ty: name, offset: start / 8, size: bits / 8, align: bits / 8 });
            rest = &rest[n..];
        }
    }

    fn bits(&self, t: &C, width: u64) -> String {
        let signed = match self.resolved(t) {
            C::Number("bool") => return "bool".into(),
            C::Number("c.Char") => self.job.target.arch != Arch::Aarch64,
            C::Number(n) => !n.starts_with("c.U"),
            C::Named(n) => standard(&n).is_some_and(|s| s.starts_with('i')),
            _ => false,
        };
        format!("{}{width}", if signed { "i" } else { "u" })
    }

    // ---- functions, variables and constants ----

    /// The declaration of a function under a name of C, which can be that of a macro.
    fn function(&mut self, f: &Func, given: &str) -> Shown {
        if f.only_here && self.job.wraps.is_none() {
            return Err("their bodies are in the header, and no library has them; `--inline FILE.c` writes functions for them".into());
        }
        let C::Function(ty) = self.resolved(&f.ty) else { return Err("Opoka has no type like theirs".into()) };
        if f.only_here && ty.variadic {
            return Err("their bodies are in the header, and they are variadic".into());
        }
        let mut taken = Names::default();
        let mut params = Vec::new();
        for (i, t) in ty.params.iter().enumerate() {
            let name = f.params.get(i).filter(|n| !n.is_empty()).map_or(format!("p{i}"), |n| snake(n.trim_start_matches('_')));
            params.push(format!("{}: {}", taken.get(&i.to_string(), || name), self.value(t)?));
        }
        if ty.variadic {
            if params.is_empty() {
                return Err("they are variadic and name no parameter".into());
            }
            params.push("...".into());
        }
        let ret = match () {
            _ if f.never_returns => " -> never".into(),
            _ if ty.ret == C::Void => String::new(),
            _ => format!(" -> {}", self.value(&ty.ret)?),
        };
        let name = self.others.get(&format!("fn {given}"), || snake(given));
        let own = self.job.effects_of.iter().find(|x| x.0 == f.name).map(|x| &x.1);
        let effects = own.map_or(if f.pure { "" } else { &self.job.effects }, String::as_str);
        let wrapper = format!("opc_{}", f.name);
        if f.only_here && self.started.insert(format!("wrapper {}", f.name)) {
            self.wrappers.push(wrapped(f, &wrapper, ty.ret == C::Void));
        }
        let symbol = if f.only_here { &wrapper } else { &f.symbol };
        Ok(format!("{}    pub fn {name}({}) effects [{effects}]{ret};", linked(&name, symbol), params.join(", ")))
    }

    /// The declaration of a variable under a name of C, which can be that of a macro.
    fn variable(&mut self, v: &Variable, given: &str) -> Shown {
        if v.only_here {
            return Err("their values are in the header, and no library has them".into());
        }
        let ty = self.show(&v.ty, false)?;
        let name = self.others.get(&format!("var {given}"), || upper(given));
        Ok(format!("{}    pub static {}{name}: {ty};", linked(&name, &v.symbol), if v.fixed { "" } else { "var " }))
    }

    fn constant(&mut self, name: &str, value: &Constant) -> Shown {
        let (ty, text) = match value {
            Constant::Whole(ty, v, hex) => {
                let shown = self.show(ty, false)?;
                let text = match self.resolved(ty) {
                    C::Number("bool") => format!("{}", *v != 0),
                    C::Number(_) | C::Named(_) if *hex && *v >= 0 => format!("{v:#x}"),
                    C::Number(_) | C::Named(_) => v.to_string(),
                    _ => return Err(NO_VALUE.into()),
                };
                (shown, text)
            }
            Constant::Float(ty, x) => {
                let text = format!("{x:?}");
                let text = if text.contains('.') { text } else { text.replacen('e', ".0e", 1) };
                (self.show(ty, false)?, text)
            }
            Constant::Address(ty, a) => {
                let calls = matches!(self.resolved(ty), C::Pointer { to, .. } if matches!(self.resolved(&to), C::Function(_)));
                let shown = self.show(ty, false)?;
                self.uses.insert("core.ptr.Ptr");
                let text = match self.resolved(ty) {
                    _ if calls && *a == 0 => "Option.none".into(),
                    _ if calls => {
                        self.uses.insert("core.c");
                        format!("c.function_at(Ptr.from_address({a:#x}))")
                    }
                    C::Pointer { fixed, .. } => {
                        let pointer = if fixed { "Ptr" } else { "PtrMut" };
                        if *a == 0 { format!("{pointer}.null()") } else { format!("{pointer}.from_address({a:#x})") }
                    }
                    _ => return Err(NO_VALUE.into()),
                };
                (shown, text)
            }
            Constant::Text(t) => {
                let bytes = unescape(t).ok_or(NO_VALUE)?;
                match String::from_utf8(bytes) {
                    Ok(s) if !s.contains('\0') => {
                        self.uses.insert("core.c.CStr");
                        ("static CStr".into(), format!("c\"{}\"", escape(&s)))
                    }
                    other => {
                        let bytes = other.map_or_else(|e| e.into_bytes(), String::into_bytes);
                        ("static Span[u8]".into(), format!("b\"{}\\0\"", bytes.iter().map(|b| format!("\\x{b:02x}")).collect::<String>()))
                    }
                }
            }
        };
        let name = self.others.get(&format!("const {name}"), || upper(name));
        Ok(format!("pub const {name}: {ty} = {text};"))
    }
}

/// Divides bit-fields, of which each has an offset and a width, among numbers of 8 to 64 bits between two limits: how
/// many fields each number takes, where it starts, and its bits. A number is aligned, unless it may be `loose`.
fn groups(list: &[(u64, u64)], (from, limit): (u64, u64), loose: bool) -> Option<Vec<(usize, u64, u64)>> {
    fn rest(list: &[(u64, u64)], i: usize, from: u64, limit: u64, loose: bool, failed: &mut HashSet<(usize, u64)>) -> Option<Vec<(usize, u64, u64)>> {
        let Some(first) = list.get(i) else { return Some(Vec::new()) };
        if failed.contains(&(i, from)) {
            return None;
        }
        for n in (1..=list.len() - i).rev() {
            for bits in [8, 16, 32, 64] {
                let step = if loose { 8 } else { bits };
                let start = first.0 / step * step;
                let end = start + bits;
                let holds = start >= from && end <= limit && list[i..i + n].iter().all(|x| x.0 + x.1 <= end);
                if holds && list.get(i + n).is_none_or(|x| x.0 >= end)
                    && let Some(mut more) = rest(list, i + n, end, limit, loose, failed) {
                        more.insert(0, (n, start, bits));
                        return Some(more);
                    }
            }
        }
        failed.insert((i, from));
        None
    }
    rest(list, 0, from, limit, loose, &mut HashSet::new())
}

/// A function in C that calls one whose body is in the header.
fn wrapped(f: &Func, name: &str, nothing: bool) -> String {
    let all = |each: &dyn Fn(usize) -> String| (0..f.given.len()).map(each).collect::<Vec<_>>().join(", ");
    // `typeof` puts types in front of a name that C would write around it.
    let named = |ty: &str, name: &str| match ty {
        t if t.contains(['(', '[']) => format!("__typeof__({t}) {name}"),
        t if t.ends_with('*') => format!("{t}{name}"),
        t => format!("{t} {name}"),
    };
    let ret = match f.whole.split_once('(') {
        Some((ret, rest)) if !rest.starts_with('*') => named(ret.trim_end(), ""),
        _ => format!("__typeof__(({})({})) ", f.name, all(&|i| format!("*(__typeof__({}) *)0", f.given[i]))),
    };
    let params = if f.given.is_empty() { "void".into() } else { all(&|i| named(&f.given[i], &format!("p{i}"))) };
    // In brackets, the name is not that of a macro.
    format!("{ret}{name}({params}) {{ {}({})({}); }}", if nothing { "" } else { "return " }, f.name, all(&|i| format!("p{i}")))
}

/// The number that an enum is in C: one without a sign, unless a constant needs one.
fn under(e: &Enumeration) -> C {
    let (min, max) = e.constants.iter().fold((0, 0), |(a, b), c| (a.min(c.1), b.max(c.1)));
    e.under.clone().unwrap_or(C::Number(match () {
        _ if min < i32::MIN as i128 || min < 0 && max > i32::MAX as i128 => "c.Long",
        _ if max > u32::MAX as i128 => "c.ULong",
        // The constants of one without a name are `int`.
        _ if min < 0 || e.key.starts_with('@') && max <= i32::MAX as i128 => "c.Int",
        _ => "c.UInt",
    }))
}

fn linked(name: &str, symbol: &str) -> String {
    if name == symbol || symbol.is_empty() { String::new() } else { format!("    @link_name(\"{symbol}\")\n") }
}

/// A struct or a union whose parts lie where C has them.
fn written(name: &str, is_union: bool, mut parts: Vec<Part>, size: u64, align: u64) -> String {
    let own = parts.iter().map(|p| p.align).max().unwrap_or(1);
    let packed = own > align || parts.iter().any(|p| p.offset % p.align != 0);
    let padding = |n: usize, size: u64| Part { name: format!("_pad{n}"), ty: format!("[u8; {size}]"), offset: 0, size, align: 1 };
    let mut fields = Vec::new();
    let natural = if packed { 1 } else { own };
    if is_union {
        let most = parts.iter().map(|p| p.size).max().unwrap_or(0);
        fields = parts;
        if up(most, align) != size {
            fields.push(padding(0, size));
        }
    } else {
        parts.sort_by_key(|p| p.offset);
        let (mut at, mut pads) = (0, 0);
        for p in parts {
            if (if packed { at } else { up(at, p.align) }) != p.offset {
                fields.push(padding(pads, p.offset - at));
                pads += 1;
            }
            at = p.offset + p.size;
            fields.push(p);
        }
        if up(at, align.max(natural)) != size {
            fields.push(padding(pads, size - at));
        }
    }
    let mut out = if align > natural { format!("@align({align})\n") } else { String::new() };
    out += if packed { "@layout(packed)\n" } else { "@layout(c)\n" };
    out += &format!("@derive(Copy, Clone, Default)\npub {} {name} {{\n", if is_union { "union" } else { "struct" });
    for f in fields {
        out += &format!("    {}{}: {},\n", if f.name.starts_with("_pad") || f.name == "_align" { "" } else { "pub " }, f.name, f.ty);
    }
    out + "}"
}

/// The bytes of a string of C between its quotes.
fn unescape(text: &str) -> Option<Vec<u8>> {
    let inside = text.strip_prefix('"')?.strip_suffix('"')?.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < inside.len() {
        if inside[i] != b'\\' {
            out.push(inside[i]);
            i += 1;
            continue;
        }
        let c = *inside.get(i + 1)?;
        i += 2;
        let digits = |from: usize, most: usize, base: u32| inside[from..].iter().take(most).take_while(|b| (**b as char).is_digit(base)).count();
        out.push(match c {
            b'n' => b'\n',
            b't' => b'\t',
            b'r' => b'\r',
            b'a' => 7,
            b'b' => 8,
            b'v' => 11,
            b'f' => 12,
            b'0'..=b'7' => {
                let n = digits(i - 1, 3, 8);
                i += n - 1;
                u32::from_str_radix(std::str::from_utf8(&inside[i - n..i]).ok()?, 8).ok()? as u8
            }
            b'x' => {
                let n = digits(i, 2, 16);
                i += n;
                u8::from_str_radix(std::str::from_utf8(&inside[i - n..i]).ok()?, 16).ok()?
            }
            other => other,
        });
    }
    Some(out)
}

fn escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() || ('\u{200e}'..='\u{2069}').contains(&c) || c == '\u{61c}' => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_of_c() {
        assert_eq!(unescape(r#""a\n\033[0m\x41\"\\\0b""#).unwrap(), b"a\n\x1b[0mA\"\\\0b");
        assert_eq!(unescape("L\"wide\""), None);
        assert_eq!(escape("é\u{1b}\"\n"), "é\\u{1b}\\\"\\n");
    }

    #[test]
    fn bit_fields_are_divided_among_numbers() {
        assert_eq!(groups(&[(0, 3), (3, 5), (8, 1)], (0, 32), false), Some(vec![(3, 0, 16)]));
        assert_eq!(groups(&[(0, 20), (64, 33)], (0, 128), false), Some(vec![(1, 0, 32), (1, 64, 64)]));
        // Across the borders of all aligned numbers.
        assert_eq!(groups(&[(96, 15), (111, 31)], (96, 160), false), None);
        assert_eq!(groups(&[(96, 15), (111, 31)], (96, 160), true), Some(vec![(2, 96, 64)]));
        assert_eq!(groups(&[(0, 13), (13, 6)], (0, 24), true), None);
        // This ends soon, although there are many ways to try.
        let mut many: Vec<(u64, u64)> = (0..400).map(|i| (8 * i, 8)).collect();
        many.push((3204, 8));
        assert_eq!(groups(&many, (0, 3212), false), None);
    }

    #[test]
    fn parts_lie_where_c_has_them() {
        let part = |name: &str, offset: u64, size: u64| Part { name: name.into(), ty: format!("u{}", size * 8), offset, size, align: size };
        let fields = |t: &str| t.lines().map(str::trim).filter(|l| !l.is_empty() && *l != "}").collect::<Vec<_>>().join(" ");
        assert_eq!(fields(&written("A", false, vec![part("a", 0, 1), part("b", 4, 4)], 8, 4)), "@layout(c) @derive(Copy, Clone, Default) pub struct A { pub a: u8, pub b: u32,");
        // Aligned more than its parts need.
        assert_eq!(fields(&written("A", false, vec![part("a", 0, 4)], 16, 16)), "@align(16) @layout(c) @derive(Copy, Clone, Default) pub struct A { pub a: u32,");
        assert_eq!(fields(&written("A", false, vec![part("a", 0, 1), part("b", 8, 4)], 16, 8)), "@align(8) @layout(c) @derive(Copy, Clone, Default) pub struct A { pub a: u8, _pad0: [u8; 7], pub b: u32,");
        // Not aligned.
        assert_eq!(fields(&written("A", false, vec![part("a", 0, 1), part("b", 1, 4)], 5, 1)), "@layout(packed) @derive(Copy, Clone, Default) pub struct A { pub a: u8, pub b: u32,");
        assert_eq!(fields(&written("A", false, vec![part("a", 0, 1), part("b", 2, 4)], 8, 2)), "@align(2) @layout(packed) @derive(Copy, Clone, Default) pub struct A { pub a: u8, _pad0: [u8; 1], pub b: u32, _pad1: [u8; 2],");
        assert_eq!(fields(&written("A", true, vec![part("a", 0, 1), part("b", 0, 4)], 4, 4)), "@layout(c) @derive(Copy, Clone, Default) pub union A { pub a: u8, pub b: u32,");
    }
}
