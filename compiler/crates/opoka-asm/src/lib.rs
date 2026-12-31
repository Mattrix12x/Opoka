//! Inline assembly (SYN-25, HW-3): what a block may say, which registers its operands get, and the
//! function that it becomes. A backend that cannot place foreign instructions between its own calls
//! that function, with the address of a place for the operands.
//!
//! What differs from one kind of processor to the next is in a module for each: its registers, how a
//! template names them, and the function around a block. Templates are in the language of the processor's
//! assembler, for x86-64 in Intel syntax.

mod aarch64;
mod machine;
mod x86_64;

pub use machine::{handler, start};

use opoka_lir::{Asm, Linkage, Register, Symbol, Type};
use opoka_target::{Arch, Features, Target};

/// What is wrong with a block: the operand, unless it is the block as a whole, and why.
#[derive(Clone, PartialEq, Debug)]
pub struct Wrong {
    pub operand: Option<usize>,
    pub what: String,
}

/// A register: a general one by its number, or one for floats and vectors.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reg {
    General(u8),
    Vector(u8),
}

/// A block whose operands have their registers.
#[derive(Clone, PartialEq, Debug)]
pub struct Plan {
    pub arch: Arch,
    /// Names of functions and of data have none: they are in the text.
    pub registers: Vec<Option<Reg>>,
    /// The template with their names in it.
    pub text: String,
}

/// The register with this name.
fn named(arch: Arch, name: &str) -> Option<Reg> {
    match arch {
        Arch::X86_64 => x86_64::named(name),
        Arch::Aarch64 => aarch64::named(name),
        Arch::Wasm64 => None,
    }
}
/// The name of a register for so many bytes.
fn name(arch: Arch, r: Reg, bytes: u32) -> String {
    match arch {
        Arch::X86_64 => x86_64::name(r, bytes),
        Arch::Aarch64 => aarch64::name(r, bytes),
        Arch::Wasm64 => String::new(),
    }
}
/// The name of a register for a letter in the template, as in `{0:e}`.
fn view(arch: Arch, r: Reg, letter: &str) -> Option<String> {
    match arch {
        Arch::X86_64 => x86_64::view(r, letter),
        Arch::Aarch64 => aarch64::view(r, letter),
        Arch::Wasm64 => None,
    }
}
/// The registers of a class, in the order in which operands get them.
fn class(arch: Arch, name: &str) -> Option<Vec<Reg>> {
    match arch {
        Arch::X86_64 => x86_64::class(name),
        Arch::Aarch64 => aarch64::class(name),
        Arch::Wasm64 => None,
    }
}
/// Why a register cannot be an operand, if it cannot.
fn reserved(arch: Arch, r: Reg) -> Option<&'static str> {
    match arch {
        Arch::X86_64 => x86_64::reserved(r),
        Arch::Aarch64 => aarch64::reserved(r),
        Arch::Wasm64 => None,
    }
}
/// The registers and the classes that there are, in words, and the class for floats.
fn known(arch: Arch) -> (&'static str, &'static str, &'static str) {
    match arch {
        Arch::X86_64 => ("rax to r15, their parts such as eax and al, and xmm0 to xmm15", "reg, reg_abcd and xmm_reg, and `sym` for the name of a function or a static", "xmm_reg"),
        Arch::Wasm64 => ("", "", ""),
        Arch::Aarch64 => ("x0 to x30, their halves w0 to w30, and v0 to v31 with their parts q0, d0, s0, h0 and b0", "reg and vreg, and `sym` for the name of a function or a static", "vreg"),
    }
}

impl Plan {
    /// How LLVM writes the register of an operand of a type, or one that is only overwritten. A name has none.
    pub fn constraint(&self, i: usize, ty: Option<Type>) -> Option<String> {
        let r = self.registers[i]?;
        let bytes = match (self.arch, r, ty) {
            (Arch::X86_64, ..) | (_, Reg::General(_), None) => 8,
            (_, Reg::Vector(_), None) => 16,
            (_, _, Some(t)) => t.size(),
        };
        Some(format!("{{{}}}", name(self.arch, r, bytes)))
    }
}

/// Checks a block for a processor and gives its operands registers. `types` has the type of each
/// operand that takes or gives something, and `names` says what the assembler calls a function or data.
pub fn plan(arch: Arch, asm: &Asm, types: &[Option<Type>], names: &dyn Fn(&Symbol) -> String) -> Result<Plan, Wrong> {
    let whole = |what: &str| Err(Wrong { operand: None, what: what.into() });
    if arch == Arch::Wasm64 {
        return whole("WebAssembly has no registers, and this compiler takes no assembly for it; `extern \"c\"` asks the host for a function");
    }
    let (o, gives) = (&asm.options, asm.operands.iter().any(|x| x.output.is_some()));
    match o {
        _ if o.no_memory && o.read_only => return whole("`nomem` says that no memory is used, and `readonly` that some is read"),
        _ if o.pure && !(o.no_memory || o.read_only) => return whole("`pure` assembly says how it uses memory: add `nomem` or `readonly`"),
        _ if o.pure && !gives => return whole("`pure` assembly does nothing but give a result, and this gives none"),
        _ if o.pure && o.no_return => return whole("assembly that does not return cannot be `pure`"),
        _ if o.no_return && gives => return whole("assembly that does not return gives no results"),
        _ => {}
    }
    let (all, classes, floats) = known(arch);
    let mut registers: Vec<Option<Reg>> = vec![None; asm.operands.len()];
    // For each register, the operand that reads it and the one that writes it.
    let mut used: Vec<(Reg, Option<usize>, Option<usize>)> = Vec::new();
    for (i, x) in asm.operands.iter().enumerate() {
        let wrong = |what: String| Err(Wrong { operand: Some(i), what });
        let ty = types.get(i).copied().flatten();
        let vector = match &x.register {
            Register::Symbol(_) => continue,
            Register::Named(name) => {
                let Some(r) = named(arch, name) else {
                    return wrong(format!("{arch} has no register `{name}` for operands; they are {all}"));
                };
                if let Some(why) = reserved(arch, r) {
                    return wrong(format!("`{name}` {why}, and cannot be an operand"));
                }
                registers[i] = Some(r);
                let at = used.iter().position(|u| u.0 == r).unwrap_or_else(|| {
                    used.push((r, None, None));
                    used.len() - 1
                });
                let u = &mut used[at];
                let writes = x.output.is_some() || x.input.is_none();
                if x.input.is_some() && u.1.replace(i).is_some() || writes && u.2.replace(i).is_some() {
                    return wrong(format!("the register `{name}` is used by another operand"));
                }
                if let (Some(a), Some(b)) = (u.1, u.2)
                    && a != b && !asm.operands[b].late {
                        return wrong(format!("`{name}` is written while the inputs are still read; use `lateout`, or `inout` for both"));
                    }
                matches!(r, Reg::Vector(_))
            }
            Register::Class(c) => {
                if x.input.is_none() && x.output.is_none() {
                    return wrong(format!("an operand without a place names the register that is overwritten, and `{c}` is a class of registers"));
                }
                match class(arch, c) {
                    Some(list) => matches!(list[0], Reg::Vector(_)),
                    None => return wrong(format!("{arch} has no register class `{c}`; the classes are {classes}")),
                }
            }
        };
        let Some(ty) = ty else { continue };
        let fits = match ty {
            Type::F32 | Type::F64 => vector,
            Type::Vector(..) => vector && ty.size() == 16,
            Type::I128 => false,
            _ => !vector,
        };
        if !fits {
            return wrong(if vector { "a vector register holds an `f32` or an `f64`; use `reg`".into() } else if ty.is_float() { format!("a float goes in a vector register; use `{floats}`") } else { "this does not fit a register".into() });
        }
    }
    for (i, x) in asm.operands.iter().enumerate() {
        let Register::Class(c) = &x.register else { continue };
        let taken = |r: Reg| used.iter().any(|u| u.0 == r) || registers.contains(&Some(r));
        let free = class(arch, c).expect("it is known").into_iter().find(|r| !taken(*r));
        let Some(r) = free else { return Err(Wrong { operand: Some(i), what: format!("no register of the class `{c}` is left") }) };
        registers[i] = Some(r);
    }
    let shown: Vec<Shown> = asm.operands.iter().zip(&registers).enumerate().map(|(i, (x, r))| match &x.register {
        Register::Symbol(s) => Shown::Name(quoted(&names(s)) + &match s {
            Symbol::Data(_, by) if *by != 0 => format!("{by:+}"),
            _ => String::new(),
        }),
        _ => Shown::Register(r.expect("each operand has one now"), types.get(i).copied().flatten().map_or(8, Type::size)),
    }).collect();
    let text = template(arch, &asm.template, &shown).map_err(|what| Wrong { operand: None, what })?;
    Ok(Plan { arch, registers, text })
}

/// What stands in a template in place of an operand.
enum Shown {
    /// A register, and how many bytes of it the operand has.
    Register(Reg, u32),
    Name(String),
}

/// A name as assemblers take it.
fn quoted(name: &str) -> String {
    let plain = name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '$')) && !name.starts_with(|c: char| c.is_ascii_digit());
    if plain { name.into() } else { format!("\"{name}\"") }
}

/// Puts the names of the registers, and of functions and data, in a template.
fn template(arch: Arch, text: &str, operands: &[Shown]) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find(['{', '}']) {
        out.push_str(&rest[..i]);
        let (brace, after) = rest[i..].split_at(1);
        if let Some(after) = after.strip_prefix(brace) {
            out.push_str(brace);
            rest = after;
            continue;
        }
        let Some((inside, after)) = after.split_once('}').filter(|_| brace == "{") else {
            return Err(format!("a `{brace}` in the template has no partner; one that is meant as such is written `{brace}{brace}`"));
        };
        rest = after;
        let (number, letter) = inside.split_once(':').unwrap_or((inside, ""));
        let k: usize = number.parse().map_err(|_| format!("`{{{inside}}}` names no operand; operands are `{{0}}`, `{{1}}` and so on"))?;
        let Some(operand) = operands.get(k) else {
            return Err(format!("the template names the operand {k}, and there {}", if operands.len() == 1 { "is one".into() } else { format!("are {}", operands.len()) }));
        };
        let shown = match operand {
            Shown::Name(n) if letter.is_empty() => n.clone(),
            Shown::Name(_) => return Err(format!("`{{{inside}}}`: a name has no parts")),
            Shown::Register(r, bytes) if letter.is_empty() => name(arch, *r, *bytes),
            Shown::Register(r, _) => view(arch, *r, letter).ok_or_else(|| format!("`{{{inside}}}`: the register has no part `{letter}`"))?,
        };
        out.push_str(&shown);
    }
    out.push_str(rest);
    Ok(out)
}

/// How far apart the operands are in the memory that the function gets.
pub const STRIDE: u32 = 16;

/// Lets the assembler take the instructions that belong to features. On x86-64 it takes them all.
pub fn extensions(target: &Target, features: &Features) -> String {
    let name = |f| match f {
        "paca" => Some("pauth"),
        // Its instructions do nothing on older processors, which is why every assembler takes them.
        "bti" => None,
        f => Some(f),
    };
    if target.arch != Arch::Aarch64 {
        return String::new();
    }
    features.iter().filter_map(name).map(|f| format!("    .arch_extension {f}\n")).collect()
}

/// The start of a file of functions, for a processor with features. Without a system, only debuggers read how to
/// get from a function to its caller, and nothing of that is in memory.
pub fn header(target: &Target, features: &Features) -> String {
    let syntax = if target.arch == Arch::X86_64 { "    .intel_syntax noprefix\n" } else { "" };
    let frames = if target.hosted() { "" } else { "    .cfi_sections .debug_frame\n" };
    format!("{syntax}{}{frames}    .text\n", extensions(target, features))
}
/// Its end: nothing here needs a stack that can be executed.
pub const FOOTER: &str = "    .section .note.GNU-stack,\"\",%progbits\n";

/// The function that a block becomes. It takes the address of the operands, which are [`STRIDE`]
/// bytes apart: it loads the inputs from there and stores the results there. The second part is the
/// number of the line, from 0, on which the template starts.
pub fn function(symbol: &str, asm: &Asm, plan: &Plan, types: &[Option<Type>]) -> (String, usize) {
    let (before, after) = match plan.arch {
        Arch::X86_64 => x86_64::around(asm, plan, types),
        Arch::Aarch64 => aarch64::around(asm, plan, types),
        Arch::Wasm64 => unreachable!("`plan` has refused it"),
    };
    wrapped(&Frame { symbol, ..Frame::default() }, &format!("    .cfi_startproc\n{before}"), &plan.text, &format!("{after}    .cfi_endproc\n"))
}

/// Where a function of assembly stands, and who sees it.
#[derive(Clone, Copy, Default)]
pub struct Frame<'a> {
    pub symbol: &'a str,
    /// What is local is seen by the object file of the same module all the same.
    pub linkage: Linkage,
    pub section: Option<&'a str>,
    /// 0 says nothing.
    pub align: u32,
}

/// A function that consists of a template alone. The second part is as in [`function`].
pub fn naked(frame: &Frame, plan: &Plan) -> (String, usize) {
    wrapped(frame, "", &plan.text, "")
}

fn wrapped(frame: &Frame, before: &str, text: &str, after: &str) -> (String, usize) {
    let name = format!("\"{}\"", frame.symbol);
    // What has a section of its own stays, as in the object files of both backends.
    let (section, back) = frame.section.map_or_else(Default::default, |s| (format!("    .section \"{s}\",\"axR\",%progbits\n"), "    .text\n"));
    let align = if frame.align == 0 { 16 } else { frame.align };
    let hidden = if frame.linkage.is_exported() { String::new() } else { format!("    .hidden {name}\n") };
    let seen = if frame.linkage == Linkage::Weak { "weak" } else { "globl" };
    let first = format!("{section}    .balign {align}\n    .{seen} {name}\n{hidden}    .type {name}, %function\n{name}:\n{before}");
    let line = first.lines().count();
    (format!("{first}{text}\n{after}    .size {name}, . - {name}\n{back}"), line)
}

/// The operands that a block reads, or those that it writes: the register, the type and the distance from the
/// address that the function gets.
fn moved<'a>(asm: &'a Asm, plan: &'a Plan, types: &'a [Option<Type>], reads: bool) -> impl Iterator<Item = (Reg, Type, u32)> + 'a {
    let which = move |i: &usize| if reads { asm.operands[*i].input.is_some() } else { asm.operands[*i].output.is_some() };
    (0..plan.registers.len()).filter(which).map(|i| (plan.registers[i].expect("a name is no value"), types[i].expect("an operand that takes or gives something has a type"), i as u32 * STRIDE))
}

#[cfg(test)]
mod tests {
    use super::*;
    use opoka_lir::{AsmOperand, AsmOptions, Value};

    /// Operands from a short form: `in reg`, `out eax`, `inout reg`, `lateout reg`, `clobber ecx`.
    fn block(template: &str, operands: &[(&str, Type)], options: AsmOptions) -> (Asm, Vec<Option<Type>>) {
        let mut types = Vec::new();
        let operands = operands.iter().map(|(text, ty)| {
            let (how, register) = text.split_once(' ').unwrap();
            let named = named(Arch::X86_64, register).is_some() || named(Arch::Aarch64, register).is_some() || register.starts_with('%');
            let register = if named { Register::Named(register.trim_start_matches('%').into()) } else { Register::Class(register.into()) };
            types.push((how != "clobber").then_some(*ty));
            AsmOperand {
                register,
                input: matches!(how, "in" | "inout").then_some(Value(0)),
                output: matches!(how, "out" | "inout" | "lateout").then_some(*ty),
                late: how == "lateout",
            }
        }).collect();
        (Asm { template: template.into(), operands, options }, types)
    }
    fn text(template: &str, operands: &[(&str, Type)]) -> Result<String, String> {
        text_for(Arch::X86_64, template, operands)
    }
    fn text_for(arch: Arch, template: &str, operands: &[(&str, Type)]) -> Result<String, String> {
        let (asm, types) = block(template, operands, AsmOptions::default());
        plan(arch, &asm, &types, &|_| "f".into()).map(|p| p.text).map_err(|w| w.what)
    }

    #[test]
    fn registers_are_named_by_the_size_of_the_operand() {
        use Type::*;
        assert_eq!(text("mov {0}, {1}", &[("out reg", I32), ("in reg", I32)]).unwrap(), "mov eax, ecx");
        assert_eq!(text("mov {0}, {1}", &[("out reg", I64), ("in reg", Type::Ptr(0))]).unwrap(), "mov rax, rcx");
        assert_eq!(text("mov {0}, {1}; {{x}}", &[("out reg", I8), ("in reg", I16)]).unwrap(), "mov al, cx; {x}");
        assert_eq!(text("{0:r} {0:e} {0:x} {0:l} {0:h} {1:l}", &[("in reg", I32), ("in r12", I64)]).unwrap(), "rax eax ax al ah r12b");
        assert_eq!(text("addsd {0}, {1} {1:y}", &[("inout xmm_reg", F64), ("in xmm_reg", F64)]).unwrap(), "addsd xmm0, xmm1 ymm1");
        // Registers with names are given out first.
        assert_eq!(text("{0} {1} {2}", &[("in reg", I64), ("in eax", I32), ("clobber rcx", I64)]).unwrap(), "rdx eax rcx");
        assert_eq!(text("{0} {1}", &[("in eax", I32), ("lateout eax", I32)]).unwrap(), "eax eax");
    }

    #[test]
    fn what_a_block_cannot_say() {
        use Type::*;
        for (template, operands, what) in [
            ("{2}", &[("in reg", I32), ("in reg", I32)][..], "the template names the operand 2, and there are 2"),
            ("{a}", &[("in reg", I32)], "`{a}` names no operand; operands are `{0}`, `{1}` and so on"),
            ("{0", &[("in reg", I32)], "a `{` in the template has no partner; one that is meant as such is written `{{`"),
            ("}", &[], "a `}` in the template has no partner; one that is meant as such is written `}}`"),
            ("{0:q}", &[("in reg", I32)], "`{0:q}`: the register has no part `q`"),
            ("{0:h}", &[("in rsi", I32)], "`{0:h}`: the register has no part `h`"),
            ("", &[("in reg32", I32)], "x86_64 has no register class `reg32`; the classes are reg, reg_abcd and xmm_reg, and `sym` for the name of a function or a static"),
            ("", &[("in x0", I32)], "x86_64 has no register `x0` for operands; they are rax to r15, their parts such as eax and al, and xmm0 to xmm15"),
            ("", &[("in esp", I32)], "`esp` holds the stack, and cannot be an operand"),
            ("", &[("in eax", I32), ("in rax", I64)], "the register `rax` is used by another operand"),
            ("", &[("in eax", I32), ("out rax", I64)], "`rax` is written while the inputs are still read; use `lateout`, or `inout` for both"),
            ("", &[("in reg", F32)], "a float goes in a vector register; use `xmm_reg`"),
            ("", &[("in xmm3", I32)], "a vector register holds an `f32` or an `f64`; use `reg`"),
            ("", &[("in reg", I128)], "this does not fit a register"),
            ("", &[("clobber reg", I32)], "an operand without a place names the register that is overwritten, and `reg` is a class of registers"),
            ("", &[("in reg_abcd", I32); 5], "no register of the class `reg_abcd` is left"),
        ] {
            assert_eq!(text(template, operands).unwrap_err(), what);
        }
        let with = |operands: &[(&str, Type)], change: fn(&mut AsmOptions)| {
            let mut o = AsmOptions::default();
            change(&mut o);
            let (asm, types) = block("", operands, o);
            plan(Arch::X86_64, &asm, &types, &|_| "f".into()).unwrap_err().what
        };
        assert!(with(&[], |o| (o.no_memory, o.read_only) = (true, true)).starts_with("`nomem` says"));
        assert!(with(&[("out reg", I32)], |o| o.pure = true).contains("add `nomem` or `readonly`"));
        assert!(with(&[], |o| (o.pure, o.no_memory) = (true, true)).contains("gives none"));
        assert!(with(&[("out reg", I32)], |o| o.no_return = true).contains("gives no results"));
    }

    #[test]
    fn names_stand_in_the_text() {
        let symbol = |s| AsmOperand { register: Register::Symbol(s), input: None, output: None, late: false };
        let (mut asm, mut types) = block("lea {0}, [rip + {1}]; {2}", &[("out reg", Type::I64)], AsmOptions::default());
        asm.operands.extend([symbol(Symbol::Func(opoka_lir::Func(0))), symbol(Symbol::Data(opoka_lir::DataId(0), 8))]);
        types.extend([None, None]);
        let names = |s: &Symbol| if let Symbol::Func(_) = s { "main.f.1".into() } else { "odd name".to_string() };
        assert_eq!(plan(Arch::X86_64, &asm, &types, &names).unwrap().text, "lea rax, [rip + main.f.1]; \"odd name\"+8");
        asm.template = "{1:x}".into();
        assert_eq!(plan(Arch::X86_64, &asm, &types, &names).unwrap_err().what, "`{1:x}`: a name has no parts");
    }

    #[test]
    fn a_naked_function_is_its_text() {
        let (asm, types) = block("ret", &[], AsmOptions { no_return: true, ..AsmOptions::default() });
        let plan = plan(Arch::Aarch64, &asm, &types, &|_| "f".into()).unwrap();
        let (text, line) = naked(&Frame { symbol: "enter", linkage: Linkage::Export, section: Some(".start.enter"), align: 2048 }, &plan);
        assert_eq!(text, "    .section \".start.enter\",\"axR\",%progbits\n    .balign 2048\n    .globl \"enter\"\n    .type \"enter\", %function\n\"enter\":\nret\n    .size \"enter\", . - \"enter\"\n    .text\n");
        assert_eq!(text.lines().nth(line), Some("ret"));
    }

    #[test]
    fn aarch64_has_other_registers() {
        use Type::*;
        let text = |template, operands: &[(&str, Type)]| text_for(Arch::Aarch64, template, operands);
        assert_eq!(text("add {0}, {1}, {2:w}", &[("out reg", I64), ("in reg", Type::Ptr(0)), ("in reg", I64)]).unwrap(), "add x0, x1, w2");
        assert_eq!(text("{0} {1} {2:x}", &[("in reg", I8), ("in reg", I16), ("in reg", I32)]).unwrap(), "w0 w1 x2");
        assert_eq!(text("fadd {0}, {0}, {1}; {1:v}.16b {{x}}", &[("inout vreg", F32), ("in vreg", F64)]).unwrap(), "fadd s0, s0, d1; v1.16b {x}");
        assert_eq!(text("{0} {1} {2}", &[("in reg", I64), ("in w0", I32), ("clobber x1", I64)]).unwrap(), "x2 w0 x1");
        // The registers that have to be saved come last.
        assert_eq!(text("{18}", &[("in reg", I64); 19]).unwrap(), "x20");
        for (operands, what) in [
            (&[("in x19", I64)][..], "`x19` may be needed by the compiler itself, and cannot be an operand"),
            (&[("in x29", I64)], "`x29` holds the frame of the function, and cannot be an operand"),
            (&[("in %eax", I32)], "aarch64 has no register `eax` for operands; they are x0 to x30, their halves w0 to w30, and v0 to v31 with their parts q0, d0, s0, h0 and b0"),
            (&[("in %x07", I32)], "aarch64 has no register `x07` for operands; they are x0 to x30, their halves w0 to w30, and v0 to v31 with their parts q0, d0, s0, h0 and b0"),
            (&[("in xmm_reg", F32)], "aarch64 has no register class `xmm_reg`; the classes are reg and vreg, and `sym` for the name of a function or a static"),
            (&[("in reg", F32)], "a float goes in a vector register; use `vreg`"),
        ] {
            assert_eq!(text("", operands).unwrap_err(), what);
        }
    }
}
