#include "t.h"
    la    t0, data
    lw    t1, 0(t0)
    EXP   t1, 0x8081f2e3, 1
    lb    t1, 0(t0)
    EXP   t1, 0xffffffe3, 2
    lb    t1, 1(t0)
    EXP   t1, 0xfffffff2, 3
    lb    t1, 2(t0)
    EXP   t1, 0xffffff81, 4
    lb    t1, 3(t0)
    EXP   t1, 0xffffff80, 5
    lbu   t1, 0(t0)
    EXP   t1, 0xe3, 6
    lbu   t1, 1(t0)
    EXP   t1, 0xf2, 7
    lbu   t1, 2(t0)
    EXP   t1, 0x81, 8
    lbu   t1, 3(t0)
    EXP   t1, 0x80, 9
    lh    t1, 0(t0)
    EXP   t1, 0xfffff2e3, 10
    lh    t1, 2(t0)
    EXP   t1, 0xffff8081, 11
    lhu   t1, 0(t0)
    EXP   t1, 0xf2e3, 12
    lhu   t1, 2(t0)
    EXP   t1, 0x8081, 13
    lb    t1, 4(t0)
    EXP   t1, 4, 14
    lb    t1, 7(t0)
    EXP   t1, 1, 15
    lh    t1, 4(t0)
    EXP   t1, 0x0304, 16
    lh    t1, 6(t0)
    EXP   t1, 0x0102, 17
    lw    t1, 4(t0)
    EXP   t1, 0x01020304, 18
    # negative offsets
    addi  t0, t0, 8
    lw    t1, -8(t0)
    EXP   t1, 0x8081f2e3, 19
    lb    t1, -5(t0)
    EXP   t1, 0xffffff80, 20
    lbu   t1, -5(t0)
    EXP   t1, 0x80, 21
    lh    t1, -6(t0)
    EXP   t1, 0xffff8081, 22
    lhu   t1, -6(t0)
    EXP   t1, 0x8081, 23
    # extreme 12-bit offsets
    la    t0, data
    addi  t0, t0, -2047
    lbu   t1, 2047(t0)
    EXP   t1, 0xe3, 24
    la    t0, data
    addi  t0, t0, 2047
    addi  t0, t0, 1
    lw    t1, -2048(t0)
    EXP   t1, 0x8081f2e3, 25
    # destination same as base
    la    t0, data
    lw    t0, 0(t0)
    EXP   t0, 0x8081f2e3, 26
    DONE
    .data
    .balign 4
data:
    .word 0x8081f2e3
    .word 0x01020304
