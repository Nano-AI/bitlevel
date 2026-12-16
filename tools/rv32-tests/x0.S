#include "t.h"
    addi  x0, x0, 5
    EXP   x0, 0, 1
    lui   x0, 0x12345
    EXP   x0, 0, 2
    auipc x0, 1
    EXP   x0, 0, 3
    li    t0, 5
    add   x0, t0, t0
    EXP   x0, 0, 4
    add   t1, x0, t0
    EXP   t1, 5, 5
    la    t0, data
    lw    x0, 0(t0)
    EXP   x0, 0, 6
    lb    x0, 0(t0)
    EXP   x0, 0, 7
    jal   x0, 1f
    nop
1:  EXP   x0, 0, 8
    mul   x0, t0, t0
    EXP   x0, 0, 9
    divu  x0, t0, x0
    EXP   x0, 0, 10
    li    t0, 7
    addi  t1, x0, 7
    EXP   t1, 7, 11
    sub   t2, x0, t0
    EXP   t2, 0xfffffff9, 12
    li    t1, 1
    sltu  t2, x0, t1
    EXP   t2, 1, 13
    li    t1, -1
    slt   t2, t1, x0
    EXP   t2, 1, 14
    sltu  t2, x0, x0
    EXP   t2, 0, 15
    DONE
    .data
    .balign 4
data:
    .word 0xffffffff
