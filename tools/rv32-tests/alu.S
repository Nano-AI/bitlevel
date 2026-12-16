#include "t.h"
    OP2 add,  0x7fffffff, 1,          0x80000000, 1
    OP2 add,  0xffffffff, 1,          0,          2
    OP2 sub,  0,          1,          0xffffffff, 3
    OP2 sub,  0x80000000, 1,          0x7fffffff, 4
    OP2 and,  0xff00ff00, 0x0ff00ff0, 0x0f000f00, 5
    OP2 or,   0xff00ff00, 0x0ff00ff0, 0xfff0fff0, 6
    OP2 xor,  0xff00ff00, 0x0ff00ff0, 0xf0f0f0f0, 7
    OP2 slt,  -1,         1,          1,          8
    OP2 sltu, 0xffffffff, 1,          0,          9
    OP2 slt,  1,          -1,         0,          10
    OP2 sltu, 1,          0xffffffff, 1,          11
    OP2 slt,  5,          5,          0,          12
    OP2 slt,  0x80000000, 0x7fffffff, 1,          13
    OP2 sltu, 0x80000000, 0x7fffffff, 0,          14
    OP2 sub,  5,          7,          0xfffffffe, 15
    li    t1, 0x1234
    add   t2, x0, t1
    EXP   t2, 0x1234, 16
    DONE
