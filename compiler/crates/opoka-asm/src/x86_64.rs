//! The registers of x86-64, and the function around a block for it.

use crate::{moved, Plan, Reg};
use opoka_lir::{Asm, Type};
use std::fmt::Write;

/// The general registers by their names for 64, 32, 16 and 8 bits.
const GENERAL: [[&str; 4]; 16] = [
    ["rax", "eax", "ax", "al"],
    ["rcx", "ecx", "cx", "cl"],
    ["rdx", "edx", "dx", "dl"],
    ["rbx", "ebx", "bx", "bl"],
    ["rsp", "esp", "sp", "spl"],
    ["rbp", "ebp", "bp", "bpl"],
    ["rsi", "esi", "si", "sil"],
    ["rdi", "edi", "di", "dil"],
    ["r8", "r8d", "r8w", "r8b"],
    ["r9", "r9d", "r9w", "r9b"],
    ["r10", "r10d", "r10w", "r10b"],
    ["r11", "r11d", "r11w", "r11b"],
    ["r12", "r12d", "r12w", "r12b"],
    ["r13", "r13d", "r13w", "r13b"],
    ["r14", "r14d", "r14w", "r14b"],
    ["r15", "r15d", "r15w", "r15b"],
];
const STACK: u8 = 4;
const FRAME: u8 = 5;
/// The registers that a function leaves as they were.
const KEPT: [u8; 5] = [3, 12, 13, 14, 15];
/// In this order, operands of a class get their registers. The last ones have to be saved.
const ORDER: [u8; 14] = [0, 1, 2, 6, 7, 8, 9, 10, 11, 3, 12, 13, 14, 15];

pub fn named(name: &str) -> Option<Reg> {
    if let Some(i) = GENERAL.iter().position(|names| names.contains(&name)) {
        return Some(Reg::General(i as u8));
    }
    let n = name.strip_prefix("xmm")?.parse().ok().filter(|n: &u8| *n < 16)?;
    (name == format!("xmm{n}")).then_some(Reg::Vector(n))
}

pub fn name(r: Reg, bytes: u32) -> String {
    match r {
        Reg::General(i) => GENERAL[i as usize][match bytes { 8 => 0, 4 => 1, 2 => 2, _ => 3 }].into(),
        Reg::Vector(i) => format!("xmm{i}"),
    }
}

pub fn view(r: Reg, letter: &str) -> Option<String> {
    Some(match (r, letter) {
        (Reg::General(_), "r") => name(r, 8),
        (Reg::General(_), "e") => name(r, 4),
        (Reg::General(_), "x") => name(r, 2),
        (Reg::General(_), "l") => name(r, 1),
        (Reg::General(i @ 0..4), "h") => ["ah", "ch", "dh", "bh"][i as usize].into(),
        (Reg::Vector(i), "x") => format!("xmm{i}"),
        (Reg::Vector(i), "y") => format!("ymm{i}"),
        (Reg::Vector(i), "z") => format!("zmm{i}"),
        _ => return None,
    })
}

pub fn class(name: &str) -> Option<Vec<Reg>> {
    Some(match name {
        "reg" | "reg_byte" => ORDER.map(Reg::General).to_vec(),
        "reg_abcd" => [0, 1, 2, 3].map(Reg::General).to_vec(),
        "xmm_reg" => (0..16).map(Reg::Vector).collect(),
        _ => return None,
    })
}

pub fn reserved(r: Reg) -> Option<&'static str> {
    matches!(r, Reg::General(STACK | FRAME)).then_some("holds the stack")
}

/// What comes before and after a block in its function: `rbp` holds the address of the operands.
pub fn around(asm: &Asm, plan: &Plan, types: &[Option<Type>]) -> (String, String) {
    let mut out = String::from("    push rbp\n    .cfi_def_cfa_offset 16\n    .cfi_offset rbp, -16\n    mov rbp, rdi\n");
    let kept: Vec<u8> = KEPT.into_iter().filter(|k| plan.registers.contains(&Some(Reg::General(*k)))).collect();
    for k in &kept {
        let r = name(Reg::General(*k), 8);
        let _ = write!(out, "    push {r}\n    .cfi_adjust_cfa_offset 8\n    .cfi_rel_offset {r}, 0\n");
    }
    // The stack is aligned to 16 bytes where the template starts.
    if kept.len() % 2 == 1 {
        out.push_str("    sub rsp, 8\n    .cfi_adjust_cfa_offset 8\n");
    }
    let each = |out: &mut String, load: bool| {
        for (r, ty, at) in moved(asm, plan, types, load) {
            let size = ty.size();
            let how = match r {
                Reg::Vector(_) => match size { 4 => "movss", 8 => "movsd", _ => "movdqu" },
                Reg::General(_) => "mov",
            };
            let width = match size { 1 => "byte", 2 => "word", 4 => "dword", 8 => "qword", _ => "xmmword" };
            let (register, memory) = (name(r, size), format!("{width} ptr [rbp + {at}]"));
            let _ = if load { writeln!(out, "    {how} {register}, {memory}") } else { writeln!(out, "    {how} {memory}, {register}") };
        }
    };
    each(&mut out, true);
    if asm.options.no_return {
        return (out, "    ud2\n".into());
    }
    let mut end = String::new();
    each(&mut end, false);
    if kept.len() % 2 == 1 {
        end.push_str("    add rsp, 8\n    .cfi_adjust_cfa_offset -8\n");
    }
    for k in kept.iter().rev() {
        let r = name(Reg::General(*k), 8);
        let _ = write!(end, "    pop {r}\n    .cfi_adjust_cfa_offset -8\n    .cfi_restore {r}\n");
    }
    end.push_str("    pop rbp\n    .cfi_def_cfa_offset 8\n    ret\n");
    (out, end)
}
