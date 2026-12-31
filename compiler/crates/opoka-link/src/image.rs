//! Where a program without an operating system goes in memory. A linker script says that; this writes a simple
//! one, for a machine whose memory is all of one kind and where something else has loaded the program.

use opoka_target::{Arch, Target};
use std::path::PathBuf;

/// What a program asks for.
#[derive(Clone, PartialEq, Default, Debug)]
pub struct Image {
    /// The address of its first byte.
    pub at: Option<u64>,
    /// The size of its stack.
    pub stack: Option<u64>,
    /// A script of its own, instead of the simple one.
    pub script: Option<PathBuf>,
}

impl Image {
    /// The text of the script. `notes` says that the program has notes for whatever loads it, in sections whose names
    /// begin with `.note.`, which loaders find by a segment of their own.
    pub fn script(&self, target: &Target, notes: bool) -> Result<String, String> {
        if let Some(path) = &self.script {
            if self.at.is_some() || self.stack.is_some() {
                return Err("a linker script says itself where the program and its stack are, so `--at` and `--stack` have no meaning with `--script`".into());
            }
            return std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()));
        }
        let at = self.at.unwrap_or(match target.arch {
            // Above what the firmware of a PC uses.
            Arch::X86_64 => 0x10_0000,
            // On the machine `virt` of QEMU, above what it leaves at the start of the memory.
            Arch::Aarch64 => 0x4008_0000,
            Arch::Wasm64 => 0,
        });
        let stack = self.stack.unwrap_or(0x1_0000).next_multiple_of(16);
        if !at.is_multiple_of(4096) {
            return Err(format!("a program starts at a multiple of 4096, and {at:#x} is none"));
        }
        let (segment, section) = if notes { ("    notes PT_NOTE FLAGS(4);\n", "    .notes ALIGN(4) : { KEEP(*(.note.*)) } :rodata :notes\n") } else { ("", "") };
        let parts = [("{notes}\n", segment), ("{note}\n", section), ("{at}", &format!("{at:#x}")), ("{stack}", &format!("{stack:#x}"))];
        Ok(parts.iter().fold(SCRIPT.to_string(), |text, (name, value)| text.replace(name, value)))
    }
}

/// What a part asks for itself decides where it begins, so its address is not said with it. The stack grows down. It lies between the first instructions, which nothing needs again, and everything else, so
/// that one that is too deep does not change what the program still uses.
const SCRIPT: &str = "ENTRY(_start)

PHDRS
{
    start PT_LOAD FLAGS(5);
    stack PT_LOAD FLAGS(6);
    text PT_LOAD FLAGS(5);
    rodata PT_LOAD FLAGS(4);
    data PT_LOAD FLAGS(6);
{notes}
}

SECTIONS
{
    . = {at};
    __image_start = .;
    .start : { KEEP(*(SORT_BY_NAME(.start.*))) } :start
    .stack ALIGN(4096) (NOLOAD) : { __stack_bottom = .; . += {stack}; __stack_top = .; } :stack
    . = ALIGN(4096);
    __text_start = .;
    .text : { *(.text .text.*) } :text
    /DISCARD/ : { *(.note.GNU-stack) *(.note.gnu.*) *(.comment) *(.eh_frame) *(.eh_frame_hdr) }
    . = ALIGN(4096);
    __rodata_start = .;
    .rodata : { *(.rodata .rodata.*) } :rodata
{note}
    . = ALIGN(4096);
    __data_start = .;
    .data : { *(.data .data.*) } :data
    .got : { *(.got .got.*) } :data
    .bss : { . = ALIGN(16); __bss_start = .; *(.bss .bss.*) *(COMMON) . = ALIGN(16); __bss_end = .; } :data
    . = ALIGN(4096);
    __image_end = .;
}
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_has_what_is_asked_for() {
        let target = Target::named("aarch64-none").unwrap();
        let usual = Image::default().script(target, false).unwrap();
        assert!(usual.contains("    . = 0x40080000;") && usual.contains(". += 0x10000;") && !usual.contains("{at}") && !usual.contains("PT_NOTE"));
        assert!(Image::default().script(target, true).unwrap().contains("    notes PT_NOTE FLAGS(4);\n}"));
        let own = Image { at: Some(0x8_0000), stack: Some(1000), script: None };
        let text = own.script(target, false).unwrap();
        assert!(text.contains("    . = 0x80000;") && text.contains(". += 0x3f0;"));
        assert!(Image { at: Some(100), ..Image::default() }.script(target, false).is_err());
        assert!(Image { script: Some("x.ld".into()), ..own }.script(target, false).unwrap_err().contains("have no meaning"));
    }
}
