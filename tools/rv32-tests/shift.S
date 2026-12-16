#include "t.h"
    OP2 sll,  1,          31,   0x80000000, 1
    OP2 sll,  0xdeadbeef, 0,    0xdeadbeef, 2
    OP2 sll,  1,          32,   1,          3
    OP2 srl,  0x80000000, 31,   1,          4
    OP2 srl,  0x80000000, 0,    0x80000000, 5
    OP2 sra,  0x80000000, 31,   0xffffffff, 6
    OP2 sra,  0x80000000, 1,    0xc0000000, 7
    OP2 sra,  0x7fffffff, 31,   0,          8
    OP2 sra,  0xfffffff0, 4,    0xffffffff, 9
    OP2 sra,  0xf0000000, 36,   0xff000000, 10
    OP2 srl,  0xf0000000, 36,   0x0f000000, 11
    OPI slli, 1,          31,   0x80000000, 12
    OPI slli, 0x12345678, 0,    0x12345678, 13
    OPI srli, 0x80000000, 31,   1,          14
    OPI srli, 0xffffffff, 0,    0xffffffff, 15
    OPI srai, 0x80000000, 31,   0xffffffff, 16
    OPI srai, 0x80000000, 0,    0x80000000, 17
    OPI srai, 0xdeadbeef, 8,    0xffdeadbe, 18
    OPI srai, 0x7fffffff, 30,   1,          19
    OPI srli, 0xdeadbeef, 8,    0x00deadbe, 20
    OPI slli, 0xdeadbeef, 8,    0xadbeef00, 21
    OPI srai, 0xdeadbeef, 31,   0xffffffff, 22
    DONE
