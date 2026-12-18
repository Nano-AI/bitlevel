#include "t.h"
    # jal link = address of the next instruction
    li    t2, 0
    auipc t4, 0
    jal   t0, 1f
    li    t2, 99
1:  sub   t1, t0, t4
    EXP   t1, 8, 1
    EXP   t2, 0, 2
    # jalr link, offset 0
    li    t2, 0
    la    t3, 1f
    auipc t4, 0
    jalr  t0, 0(t3)
    li    t2, 99
1:  sub   t1, t0, t4
    EXP   t1, 8, 3
    EXP   t2, 0, 4
    # jalr clears bit 0 of the target
    li    t2, 0
    la    t3, 1f
    addi  t3, t3, 1
    jalr  t0, 0(t3)
    li    t2, 99
1:  EXP   t2, 0, 5
    # jalr bit 0 cleared via the immediate
    li    t2, 0
    la    t3, 1f
    jalr  t0, 1(t3)
    li    t2, 99
1:  EXP   t2, 0, 6
    # jalr negative offset
    li    t2, 0
    la    t3, 1f
    addi  t3, t3, 8
    jalr  x0, -8(t3)
    li    t2, 99
1:  EXP   t2, 0, 7
    # jalr with rd == rs1: target read before link is written
    la    t3, 1f
    auipc t4, 0
    jalr  t3, 0(t3)
    li    t2, 99
1:  sub   t1, t3, t4
    EXP   t1, 8, 8
    # jal x0 writes no link
    li    t0, 0x55
    jal   x0, 1f
    li    t0, 99
1:  EXP   t0, 0x55, 9
    # backward jal as a call, return with ret
    j     2f
1:  addi  a0, a0, 1
    ret
2:  li    a0, 41
    jal   ra, 1b
    EXP   a0, 42, 10
    # long forward jal (offset > 4096)
    li    t2, 0
    jal   x0, 1f
    .space 5000
    li    t2, 99
1:  EXP   t2, 0, 11
    # long backward jal (offset < -4096)
    li    t2, 0
    j     2f
1:  li    t2, 1
    j     4f
    .space 5000
2:  jal   x0, 1b
4:  EXP   t2, 1, 12
    DONE
