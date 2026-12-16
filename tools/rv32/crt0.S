# Start-up: set sp, zero .bss, call main, halt with its return value (0 = pass).
    .section .text.init
    .globl _start
_start:
    lui   sp, 0x01000
    la    t0, __bss_start
    la    t1, __bss_end
1:  bgeu  t0, t1, 2f
    sw    zero, 0(t0)
    addi  t0, t0, 4
    j     1b
2:  jal   ra, main
    li    t0, 0x30000014
    sw    a0, 0(t0)
3:  j     3b
