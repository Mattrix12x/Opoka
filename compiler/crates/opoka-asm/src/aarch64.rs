//! The registers of AArch64, and the function around a block for it.

use crate::{moved, Plan, Reg};
use opoka_lir::{Asm, Type};
use std::fmt::Write;

/// The register that some systems keep for themselves.
const PLATFORM: u8 = 18;
/// LLVM may need it itself, to find the frame of a function.
const BASE: u8 = 19;
const FRAME: u8 = 29;

pub fn named(name: &str) -> Option<Reg> {
    let number = |prefix: &str, most: u8| {
        let n = name.strip_prefix(prefix)?.parse().ok().filter(|n: &u8| *n <= most)?;
        (name == format!("{prefix}{n}")).then_some(n)
    };
    if let Some(n) = number("x", 30).or_else(|| number("w", 30)) {
        return Some(Reg::General(n));
    }
    ["v", "q", "d", "s", "h", "b"].iter().find_map(|p| number(p, 31)).map(Reg::Vector)
}

pub fn name(r: Reg, bytes: u32) -> String {
    match r {
        Reg::General(i) => format!("{}{i}", if bytes == 8 { "x" } else { "w" }),
        Reg::Vector(i) => format!("{}{i}", match bytes { 1 => "b", 2 => "h", 4 => "s", 8 => "d", _ => "q" }),
    }
}

pub fn view(r: Reg, letter: &str) -> Option<String> {
    match r {
        Reg::General(i) => matches!(letter, "x" | "w").then(|| format!("{letter}{i}")),
        Reg::Vector(i) => matches!(letter, "v" | "q" | "d" | "s" | "h" | "b").then(|| format!("{letter}{i}")),
    }
}

pub fn class(name: &str) -> Option<Vec<Reg>> {
    let vectors = |n: u8| (0..8).chain(16..32).chain(8..16).filter(move |v| *v < n).map(Reg::Vector).collect();
    Some(match name {
        // Those that a function may change come first. The last ones have to be saved.
        "reg" => (0..18).chain(20..29).chain([30]).map(Reg::General).collect(),
        "vreg" => vectors(32),
        "vreg_low16" => vectors(16),
        _ => return None,
    })
}

pub fn reserved(r: Reg) -> Option<&'static str> {
    match r {
        Reg::General(PLATFORM) => Some("belongs to the system on some machines"),
        Reg::General(BASE) => Some("may be needed by the compiler itself"),
        Reg::General(FRAME) => Some("holds the frame of the function"),
        _ => None,
    }
}

/// What comes before and after a block in its function: `x29` holds the address of the operands.
pub fn around(asm: &Asm, plan: &Plan, types: &[Option<Type>]) -> (String, String) {
    let mut out = String::from("    stp x29, x30, [sp, #-16]!\n    .cfi_def_cfa_offset 16\n    .cfi_offset x29, -16\n    .cfi_offset x30, -8\n    mov x29, x0\n");
    // A function leaves these as they were, of the vector registers the lower half.
    let kept: Vec<Reg> = plan.registers.iter().flatten().copied().filter(|r| matches!(r, Reg::General(19..=28) | Reg::Vector(8..=15))).collect();
    for r in &kept {
        let _ = write!(out, "    str {0}, [sp, #-16]!\n    .cfi_adjust_cfa_offset 16\n    .cfi_rel_offset {0}, 0\n", name(*r, 8));
    }
    let each = |out: &mut String, load: bool| {
        for (r, ty, at) in moved(asm, plan, types, load) {
            let size = ty.size();
            // Two of the smallest have instructions of their own; the register is a `w` for both.
            let part = if matches!(r, Reg::General(_)) { match size { 1 => "b", 2 => "h", _ => "" } } else { "" };
            let _ = writeln!(out, "    {}{part} {}, [x29, #{at}]", if load { "ldr" } else { "str" }, name(r, size));
        }
    };
    each(&mut out, true);
    if asm.options.no_return {
        return (out, "    udf #0\n".into());
    }
    let mut end = String::new();
    each(&mut end, false);
    for r in kept.iter().rev() {
        let _ = write!(end, "    ldr {0}, [sp], #16\n    .cfi_adjust_cfa_offset -16\n    .cfi_restore {0}\n", name(*r, 8));
    }
    end.push_str("    ldp x29, x30, [sp], #16\n    .cfi_def_cfa_offset 0\n    .cfi_restore x29\n    .cfi_restore x30\n    ret\n");
    (out, end)
}
