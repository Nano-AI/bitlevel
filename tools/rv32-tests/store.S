#include "t.h"
.macro RESET
    la    t0, buf
    li    t1, 0x11223344
    sw    t1, 0(t0)
    li    s0, 0xdeadbeef
.endm
    RESET
    sb    s0, 0(t0)
    lw    t2, 0(t0)
    EXP   t2, 0x112233ef, 1
    RESET
    sb    s0, 1(t0)
    lw    t2, 0(t0)
    EXP   t2, 0x1122ef44, 2
    RESET
    sb    s0, 2(t0)
    lw    t2, 0(t0)
    EXP   t2, 0x11ef3344, 3
    RESET
    sb    s0, 3(t0)
    lw    t2, 0(t0)
    EXP   t2, 0xef223344, 4
    RESET
    sh    s0, 0(t0)
    lw    t2, 0(t0)
    EXP   t2, 0x1122beef, 5
    RESET
    sh    s0, 2(t0)
    lw    t2, 0(t0)
    EXP   t2, 0xbeef3344, 6
    RESET
    sw    s0, 0(t0)
    lw    t2, 0(t0)
    EXP   t2, 0xdeadbeef, 7
    # negative offsets
    RESET
    addi  t0, t0, 8
    sw    s0, -8(t0)
    lw    t2, -8(t0)
    EXP   t2, 0xdeadbeef, 8
    RESET
    addi  t0, t0, 8
    sb    s0, -5(t0)
    lw    t2, -8(t0)
    EXP   t2, 0xef223344, 9
    RESET
    addi  t0, t0, 8
    sh    s0, -6(t0)
    lw    t2, -8(t0)
    EXP   t2, 0xbeef3344, 10
    # extreme 12-bit offsets
    RESET
    addi  t0, t0, -2047
    sb    s0, 2047(t0)
    lw    t2, 2047(t0)
    la    t0, buf
    lw    t2, 0(t0)
    EXP   t2, 0x112233ef, 11
    RESET
    addi  t0, t0, 2047
    addi  t0, t0, 1
    sw    s0, -2048(t0)
    la    t0, buf
    lw    t2, 0(t0)
    EXP   t2, 0xdeadbeef, 12
    # x0 stores zero
    RESET
    sw    x0, 0(t0)
    lw    t2, 0(t0)
    EXP   t2, 0, 13
    # no store touched the neighbouring word
    la    t0, buf
    lw    t2, 4(t0)
    EXP   t2, 0x55667788, 14
    DONE
    .data
    .balign 4
buf:
    .word 0
    .word 0x55667788
