    .text
    .globl twice
twice:
    lea (%rdi, %rdi), %rax
    ret

    .section .rodata
    .globl FIVE
    .balign 8
FIVE:
    .quad 5
