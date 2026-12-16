#include "t.h"
    OPI addi,  5,          -7,    0xfffffffe, 1
    OPI addi,  0x7fffffff, 1,     0x80000000, 2
    OPI slti,  -1,         1,     1,          3
    OPI sltiu, -1,         1,     0,          4
    OPI slti,  1,          -1,    0,          5
    OPI sltiu, 1,          -1,    1,          6
    OPI sltiu, 0,          1,     1,          7
    OPI sltiu, 5,          0,     0,          8
    OPI xori,  0x0f0f0f0f, -1,    0xf0f0f0f0, 9
    OPI xori,  0xff,       0x7ff, 0x700,      10
    OPI ori,   0x0f,       -16,   0xffffffff, 11
    OPI ori,   1,          0x700, 0x701,      12
    OPI andi,  0xffffffff, -2048, 0xfffff800, 13
    OPI andi,  0x12345678, 0x7ff, 0x678,      14
    lui   t2, 0x12345
    EXP   t2, 0x12345000, 15
    lui   t2, 0xfffff
    EXP   t2, 0xfffff000, 16
    lui   t2, 0x80000
    EXP   t2, 0x80000000, 17
    auipc t0, 0
    auipc t1, 0
    sub   t2, t1, t0
    EXP   t2, 4, 18
    auipc t0, 0
    auipc t1, 1
    sub   t2, t1, t0
    EXP   t2, 0x1004, 19
    auipc t0, 0
    auipc t1, 0xfffff
    sub   t2, t1, t0
    EXP   t2, 0xfffff004, 20
    DONE
