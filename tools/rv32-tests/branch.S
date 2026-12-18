#include "t.h"
    BR beq,  5,          5,          1, 1
    BR beq,  5,          6,          0, 2
    BR bne,  5,          6,          1, 3
    BR bne,  5,          5,          0, 4
    BR blt,  -1,         1,          1, 5
    BR blt,  1,          -1,         0, 6
    BR blt,  5,          5,          0, 7
    BR blt,  0x80000000, 0x7fffffff, 1, 8
    BR bge,  1,          -1,         1, 9
    BR bge,  -1,         1,          0, 10
    BR bge,  5,          5,          1, 11
    BR bge,  0x7fffffff, 0x80000000, 1, 12
    BR bltu, 1,          -1,         1, 13
    BR bltu, -1,         1,          0, 14
    BR bltu, 5,          5,          0, 15
    BR bltu, 0x7fffffff, 0x80000000, 1, 16
    BR bgeu, -1,         1,          1, 17
    BR bgeu, 1,          -1,         0, 18
    BR bgeu, 5,          5,          1, 19
    BR bgeu, 0x80000000, 0x7fffffff, 1, 20
    # backward branch: count to 10
    li    t0, 0
    li    t1, 10
1:  addi  t0, t0, 1
    bne   t0, t1, 1b
    EXP   t0, 10, 21
    # backward branch: sum 1..10
    li    t0, 0
    li    t2, 1
    li    t1, 11
1:  add   t0, t0, t2
    addi  t2, t2, 1
    blt   t2, t1, 1b
    EXP   t0, 55, 22
    # long backward branch (offset about -3000)
    li    t2, 0
    j     2f
1:  li    t2, 1
    j     4f
    .space 3000
2:  beq   x0, x0, 1b
4:  EXP   t2, 1, 23
    # long forward branch over data that is never executed
    li    t2, 0
    beq   x0, x0, 1f
    .space 3000
    li    t2, 99
1:  EXP   t2, 0, 24
    # backward branch: bge (signed countdown through 0 to -1)
    li    t0, 3
1:  addi  t0, t0, -1
    bge   t0, x0, 1b
    EXP   t0, -1, 25
    # backward branch: bltu (unsigned near UINT32_MAX)
    li    t0, 0xfffffffc
    li    t1, 0xffffffff
1:  addi  t0, t0, 1
    bltu  t0, t1, 1b
    EXP   t0, 0xffffffff, 26
    # backward branch: bgeu (unsigned with MSB=1)
    li    t0, 0x80000002
    li    t1, 0x80000000
1:  addi  t0, t0, -1
    bgeu  t0, t1, 1b
    EXP   t0, 0x7fffffff, 27
    # backward branch: beq (taken once, then falls through)
    li    t0, 0
    li    t1, 1
1:  addi  t0, t0, 1
    beq   t0, t1, 1b
    EXP   t0, 2, 28
    DONE
