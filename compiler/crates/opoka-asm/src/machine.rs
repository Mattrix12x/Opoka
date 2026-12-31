//! Code that programs without an operating system need and no language but assembly can say: their first
//! instructions, and what stands around a handler of interrupts. In the texts, `{0}` is the function that they
//! lead to.

use opoka_target::{Arch, Features, Target};
use std::fmt::Write;

/// The first instructions of a program: a stack, floats and vectors, and zeros in all data that starts with
/// them. `{1}` is the end of the stack, and `{2}` and `{3}` are the start and the end of the zeros.
pub fn start(target: &Target, features: &Features) -> String {
    match target.arch {
        Arch::X86_64 => x86_64_start(target, features),
        // Code for a kernel does not need floats, and what is off stays off.
        Arch::Aarch64 if target.kernel => AARCH64_START.replace(AARCH64_FLOATS, ""),
        Arch::Aarch64 => AARCH64_START.into(),
        Arch::Wasm64 => unreachable!("its start is a function like others"),
    }
}

/// The processor is in its 64-bit mode already, which needs tables that only the program or what loads it knows.
fn x86_64_start(target: &Target, features: &Features) -> String {
    let mut out = String::from("    lea rsp, [rip + {1}]\n    xor ebp, ebp\n");
    if !target.kernel {
        x86_64_floats(&mut out, features);
    }
    out + "    cld
    lea rdi, [rip + {2}]
    lea rcx, [rip + {3}]
    sub rcx, rdi
    shr rcx, 3
    xor eax, eax
    rep stosq
    call {0}
    ud2"
}

/// Switches floats and vectors on.
fn x86_64_floats(out: &mut String, features: &Features) {
    out.push_str(
        "    mov rax, cr0
    and eax, 0xfffffffb
    or eax, 2
    mov cr0, rax
    mov rax, cr4
    or eax, 0x600
    mov cr4, rax
",
    );
    if features.has("avx") {
        // The processor keeps the registers of AVX only for a system that says it knows them.
        let known = if features.has("avx512f") { 0xe7 } else { 7 };
        let _ = write!(out, "    or eax, 0x40000\n    mov cr4, rax\n    xor ecx, ecx\n    xgetbv\n    or eax, {known}\n    xsetbv\n");
    }
}

const AARCH64_FLOATS: &str = "    mov x0, #(3 << 20)
    msr cpacr_el1, x0
    isb
";

/// Some machines start programs at the level of a hypervisor (EL2). They go on at that of a system (EL1), where
/// handlers of interrupts expect to be.
const AARCH64_START: &str = "    mrs x0, CurrentEL
    cmp x0, #8
    b.ne 1f
    mov x0, #(1 << 31)
    msr hcr_el2, x0
    mrs x0, cnthctl_el2
    orr x0, x0, #3
    msr cnthctl_el2, x0
    msr cntvoff_el2, xzr
    mov x0, #0x0800
    movk x0, #0x30d0, lsl #16
    msr sctlr_el1, x0
    mov x0, #0x3c5
    msr spsr_el2, x0
    adr x0, 1f
    msr elr_el2, x0
    eret
1:  msr spsel, #1
    mov x0, #(3 << 20)
    msr cpacr_el1, x0
    isb
    adrp x0, {1}
    add x0, x0, :lo12:{1}
    mov sp, x0
    adrp x0, {2}
    add x0, x0, :lo12:{2}
    adrp x1, {3}
    add x1, x1, :lo12:{3}
2:  cmp x0, x1
    b.hs 3f
    str xzr, [x0], #8
    b 2b
3:  mov x29, xzr
    mov x30, xzr
    b {0}";

/// What the processor calls for an interrupt: it saves what a function may change, calls the handler, and goes
/// back. With one parameter or two, the handler gets the registers of the interrupted code, and with two also
/// the error code that the processor has put on the stack. The handlers of a kernel do not touch floats and
/// vectors, so those stay where they are.
pub fn handler(target: &Target, features: &Features, params: usize) -> String {
    match target.arch {
        Arch::X86_64 => x86_64_handler(target, features, params),
        Arch::Aarch64 => aarch64_handler(target, params),
        Arch::Wasm64 => unreachable!("it has no interrupts"),
    }
}

/// In the order in which they are pushed. The first nine are those that a function may change.
const PUSHED: [&str; 15] = ["rax", "rcx", "rdx", "rsi", "rdi", "r8", "r9", "r10", "r11", "rbx", "rbp", "r12", "r13", "r14", "r15"];
/// The same for `core.arch.InterruptFrame`, whose last field is pushed first.
const FRAMED: [&str; 15] = ["rax", "rcx", "rdx", "rbx", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15"];

fn x86_64_handler(target: &Target, features: &Features, params: usize) -> String {
    let mut out = String::new();
    // For most exceptions there is no error code. The place for it is there in any case.
    if params == 1 {
        out.push_str("    push 0\n");
    }
    let saved = if params == 0 { &PUSHED[..9] } else { &FRAMED[..] };
    for r in saved {
        let _ = writeln!(out, "    push {r}");
    }
    let (register, count, bytes, instruction) = match () {
        _ if target.kernel => ("", 0, 0, ""),
        _ if features.has("avx512f") => ("zmm", 32, 64, "vmovups"),
        _ if features.has("avx") => ("ymm", 16, 32, "vmovups"),
        _ => ("xmm", 16, 16, "movups"),
    };
    let masks = if features.has("avx512f") { 8 } else { 0 };
    let mask = if features.has("avx512bw") { "kmovq" } else { "kmovw" };
    // The processor has aligned the stack to 16 bytes before it pushed five or six words.
    let odd = if params == 0 { 0 } else { 8 };
    let space = count * bytes + 8 * masks + if target.kernel { 0 } else { 16 };
    if params > 0 {
        out.push_str("    mov rdi, rsp\n");
    }
    if params == 2 {
        let _ = writeln!(out, "    mov rsi, [rsp + {}]", 8 * FRAMED.len());
    }
    let _ = writeln!(out, "    sub rsp, {}\n    cld", space + odd);
    for i in 0..count {
        let _ = writeln!(out, "    {instruction} [rsp + {}], {register}{i}", 16 + i * bytes);
    }
    for i in 0..masks {
        let _ = writeln!(out, "    {mask} [rsp + {}], k{i}", 16 + count * bytes + 8 * i);
    }
    // How floats are rounded, and which of their exceptions are told.
    let (own, back) = if target.kernel { ("", "") } else { ("    stmxcsr [rsp]\n    mov dword ptr [rsp + 4], 0x1f80\n    ldmxcsr [rsp + 4]\n", "    ldmxcsr [rsp]\n") };
    let _ = write!(out, "{own}    call {{0}}\n{back}");
    for i in 0..masks {
        let _ = writeln!(out, "    {mask} k{i}, [rsp + {}]", 16 + count * bytes + 8 * i);
    }
    for i in 0..count {
        let _ = writeln!(out, "    {instruction} {register}{i}, [rsp + {}]", 16 + i * bytes);
    }
    let _ = writeln!(out, "    add rsp, {}", space + odd);
    for r in saved.iter().rev() {
        let _ = writeln!(out, "    pop {r}");
    }
    if params > 0 {
        out.push_str("    add rsp, 8\n");
    }
    out + "    iretq"
}

fn aarch64_handler(target: &Target, params: usize) -> String {
    // Where the words are is what `core.arch.InterruptFrame` says. Without it, `x19` to `x29` stay as they are.
    let saved: Vec<u32> = if params == 0 { (0..19).chain([30]).collect() } else { (0..31).collect() };
    let registers = if target.kernel { &["elr_el1", "spsr_el1"][..] } else { &["elr_el1", "spsr_el1", "fpcr", "fpsr"] };
    let state = 8 * saved.len();
    let vectors = (state + 8 * registers.len()).next_multiple_of(16);
    let space = vectors + if target.kernel { 0 } else { 32 * 16 };
    let mut out = format!("    sub sp, sp, #{space}\n");
    let each = |out: &mut String, one: &str, two: &str| {
        for (i, pair) in saved.chunks(2).enumerate() {
            let _ = match pair {
                [a, b] => writeln!(out, "    {two} x{a}, x{b}, [sp, #{}]", 16 * i),
                _ => writeln!(out, "    {one} x{}, [sp, #{}]", pair[0], 16 * i),
            };
        }
    };
    let floats = |out: &mut String, how: &str| {
        for i in 0..if target.kernel { 0 } else { 16 } {
            let _ = writeln!(out, "    {how} q{}, q{}, [sp, #{}]", 2 * i, 2 * i + 1, vectors + 32 * i);
        }
    };
    each(&mut out, "str", "stp");
    for (i, r) in registers.iter().enumerate() {
        let _ = write!(out, "    mrs x1, {r}\n    str x1, [sp, #{}]\n", state + 8 * i);
    }
    floats(&mut out, "stp");
    if !target.kernel {
        out.push_str("    msr fpcr, xzr\n");
    }
    if params > 0 {
        out.push_str("    mov x0, sp\n");
    }
    // The handler may have allowed other interrupts, which would change where this one goes back to.
    out.push_str("    bl {0}\n    msr daifset, #3\n");
    floats(&mut out, "ldp");
    for (i, r) in registers.iter().enumerate() {
        let _ = write!(out, "    ldr x1, [sp, #{}]\n    msr {r}, x1\n", state + 8 * i);
    }
    each(&mut out, "ldr", "ldp");
    let _ = write!(out, "    add sp, sp, #{space}\n    eret");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> &'static Target {
        Target::named(name).expect("it is known")
    }
    fn count(text: &str, what: &str) -> usize {
        text.lines().filter(|l| l.trim_start().starts_with(what)).count()
    }

    /// What is put on the stack is taken from it, and only a kernel leaves floats and vectors out.
    #[test]
    fn handlers_save_what_the_processor_has() {
        for params in 0..3 {
            for (features, register, n) in [("", "xmm", 16), ("avx2", "ymm", 16), ("avx512bw", "zmm", 32)] {
                let mut all = Features::default();
                if !features.is_empty() {
                    all.add(named("x86_64-none"), features).unwrap();
                }
                let text = handler(named("x86_64-none"), &all, params);
                assert_eq!(text.matches(register).count(), 2 * n, "{features}");
                assert_eq!(text.matches("kmovq").count(), if n == 32 { 16 } else { 0 });
            }
            let kernel = handler(named("x86_64-kernel"), &Features::default(), params);
            assert!(!kernel.contains("mm") && !kernel.contains("mxcsr"), "{kernel}");
            assert_eq!(count(&kernel, "push r"), count(&kernel, "pop r"));
            let arm = handler(named("aarch64-none"), &Features::default(), params);
            assert_eq!((count(&arm, "stp q"), count(&arm, "ldp q"), arm.matches("fpcr").count()), (16, 16, 3));
            let kernel = handler(named("aarch64-kernel"), &Features::default(), params);
            assert!(!kernel.contains('q') && !kernel.contains("fp"), "{kernel}");
            assert_eq!(count(&kernel, "stp"), count(&kernel, "ldp"));
        }
    }

    #[test]
    fn only_programs_switch_floats_on() {
        let none = Features::default();
        let mut avx = Features::default();
        avx.add(named("x86_64-none"), "avx").unwrap();
        assert!(!start(named("x86_64-none"), &none).contains("xsetbv") && start(named("x86_64-none"), &avx).contains("or eax, 7\n    xsetbv"));
        assert!(start(named("aarch64-none"), &none).contains("cpacr_el1"));
        for t in ["x86_64-kernel", "aarch64-kernel"] {
            let text = start(named(t), &none);
            assert!(!text.contains("cpacr") && !text.contains("cr4") && text.contains("{3}"), "{text}");
        }
    }
}
