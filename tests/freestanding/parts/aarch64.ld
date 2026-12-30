/* Where the parts of a program are on QEMU's machine `virt`. */
ENTRY(_start)

SECTIONS
{
    . = 0x40200000;
    .text : { KEEP(*(.start.*)) *(.text .text.*) }
    . = ALIGN(4096);
    .rodata : { *(.rodata .rodata.*) }
    .numbers ALIGN(4) : { __numbers_start = .; KEEP(*(.numbers)) __numbers_end = .; }
    . = ALIGN(4096);
    .data : { *(.data .data.*) }
    .bss : { *(.bss .bss.*) }
    .stack ALIGN(16) (NOLOAD) : { . += 0x2000; __stack_top = .; }
}
