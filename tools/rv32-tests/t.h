/* Shared test macros. Build with -DGROUP=<name>. Expected values in each test are constants
   worked out by hand from the RISC-V spec, never produced by running a model.
   t5 = case number, t6 = expected value (both reserved). */
#define STR(x) #x
#define XSTR(x) STR(x)

    .text
    .globl main
main:
    mv    s11, ra

/* fail if reg != val */
.macro EXP reg, val, n
    li    t6, \val
    li    t5, \n
    bne   \reg, t6, fail
.endm

/* t2 = op t0, t1  where t0=a, t1=b */
.macro OP2 op, a, b, exp, n
    li    t0, \a
    li    t1, \b
    \op   t2, t0, t1
    EXP   t2, \exp, \n
.endm

/* t2 = op t0, imm */
.macro OPI op, a, imm, exp, n
    li    t0, \a
    \op   t2, t0, \imm
    EXP   t2, \exp, \n
.endm

/* conditional branch: t2 = 1 if taken */
.macro BR op, a, b, exp, n
    li    t0, \a
    li    t1, \b
    li    t2, 0
    \op   t0, t1, 1f
    j     2f
1:  li    t2, 1
2:  EXP   t2, \exp, \n
.endm

.macro DONE
    mv    ra, s11
    li    a0, 0
    ret

fail:
    li    t0, 0x30000000
    la    a1, s_fail
    jal   ra, puts
    la    a1, s_group
    jal   ra, puts
    li    t1, 32
    sb    t1, 0(t0)
    mv    t2, t5
    li    t3, 0
    li    t4, 10
1:  blt   t2, t4, 2f
    addi  t2, t2, -10
    addi  t3, t3, 1
    j     1b
2:  beqz  t3, 3f
    addi  t3, t3, 48
    sb    t3, 0(t0)
3:  addi  t2, t2, 48
    sb    t2, 0(t0)
    li    t1, 10
    sb    t1, 0(t0)
    li    t1, 0x30000014
    sw    t5, 0(t1)
4:  j     4b

puts:
    lbu   a2, 0(a1)
    beqz  a2, 1f
    sb    a2, 0(t0)
    addi  a1, a1, 1
    j     puts
1:  ret

    .section .rodata
s_fail:  .asciz "FAIL "
s_group: .asciz XSTR(GROUP)
.endm
