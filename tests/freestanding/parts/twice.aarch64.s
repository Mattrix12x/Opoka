    .text
    .globl twice
twice:
    add x0, x0, x0
    ret

    .section .rodata
    .globl FIVE
    .balign 8
FIVE:
    .quad 5
