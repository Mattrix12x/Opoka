/* Where the parts of a program are on a PC. The note tells QEMU where to start. */
ENTRY(_start)

PHDRS
{
    code PT_LOAD FLAGS(5);
    data PT_LOAD FLAGS(6);
    notes PT_NOTE FLAGS(4);
}

SECTIONS
{
    . = 0x200000;
    .text : { KEEP(*(.start.*)) *(.text .text.*) } :code
    . = ALIGN(4096);
    .rodata : { *(.rodata .rodata.*) } :code
    .numbers ALIGN(4) : { __numbers_start = .; KEEP(*(.numbers)) __numbers_end = .; } :code
    .notes ALIGN(4) : { KEEP(*(.note.pvh)) } :code :notes
    . = ALIGN(4096);
    .data : { *(.data .data.*) } :data
    .bss : { *(.bss .bss.*) } :data
    .stack ALIGN(16) (NOLOAD) : { . += 0x2000; __stack_top = .; } :data
}
