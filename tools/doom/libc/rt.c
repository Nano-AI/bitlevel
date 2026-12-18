/* libgcc helpers the link step needs: RV32IM has no 64-bit divide. Soft-float helpers come
 * from LLVM compiler-rt (third_party/compiler-rt-builtins). */
#include <stdint.h>

static uint64_t udivmod(uint64_t n, uint64_t d, uint64_t *rem) {
    if (d == 0) { /* match RISC-V DIVU/REMU: quotient all ones, remainder n */
        *rem = n;
        return ~0ull;
    }
    if ((n | d) >> 32 == 0) {
        *rem = (uint32_t)n % (uint32_t)d;
        return (uint32_t)n / (uint32_t)d;
    }
    uint64_t q = 0;
    if (n >= d) {
        int shift = __builtin_clzll(d) - __builtin_clzll(n);
        d <<= shift;
        for (int i = 0; i <= shift; i++, d >>= 1) {
            q <<= 1;
            if (n >= d) n -= d, q |= 1;
        }
    }
    *rem = n;
    return q;
}

uint64_t __udivdi3(uint64_t n, uint64_t d) {
    uint64_t r;
    return udivmod(n, d, &r);
}

int64_t __divdi3(int64_t n, int64_t d) {
    if (d == 0) return -1;
    uint64_t r, q = udivmod(n < 0 ? -(uint64_t)n : (uint64_t)n, d < 0 ? -(uint64_t)d : (uint64_t)d, &r);
    return (n < 0) != (d < 0) ? (int64_t)(-(uint64_t)q) : (int64_t)q;
}
