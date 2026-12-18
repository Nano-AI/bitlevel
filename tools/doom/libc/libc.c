/* Minimal C library for the BitLevel Doom cartridge. See libc.h. */
#include "libc.h"

#define CONSOLE ((volatile uint8_t *)0x30000000)
#define WAD_SIZE (*(volatile uint32_t *)0x30000010)
#define HALT (*(volatile uint32_t *)0x30000014)
#define ROM_BASE ((const uint8_t *)0x10000000)
#define STACK_RESERVE (1u << 20)
#define RAM_TOP 0x01000000u

int errno;

/* ---- string.h ---- */

void *memcpy(void *dst, const void *src, size_t n) {
    uint8_t *d = dst;
    const uint8_t *s = src;
    if ((((uintptr_t)d | (uintptr_t)s) & 3) == 0)
        for (; n >= 4; n -= 4, d += 4, s += 4) *(uint32_t *)d = *(const uint32_t *)s;
    while (n--) *d++ = *s++;
    return dst;
}

void *memmove(void *dst, const void *src, size_t n) {
    uint8_t *d = dst;
    const uint8_t *s = src;
    if (d <= s || d >= s + n) return memcpy(dst, src, n);
    while (n--) d[n] = s[n];
    return dst;
}

void *memset(void *dst, int c, size_t n) {
    uint8_t *d = dst;
    if (((uintptr_t)d & 3) == 0) {
        uint32_t w = (uint8_t)c * 0x01010101u;
        for (; n >= 4; n -= 4, d += 4) *(uint32_t *)d = w;
    }
    while (n--) *d++ = (uint8_t)c;
    return dst;
}

void *memchr(const void *s, int c, size_t n) {
    const uint8_t *p = s;
    for (; n; n--, p++)
        if (*p == (uint8_t)c) return (void *)p;
    return NULL;
}

int memcmp(const void *a, const void *b, size_t n) {
    const uint8_t *x = a, *y = b;
    for (; n; n--, x++, y++)
        if (*x != *y) return *x - *y;
    return 0;
}

size_t strlen(const char *s) {
    const char *p = s;
    while (*p) p++;
    return p - s;
}

char *strcpy(char *dst, const char *src) {
    char *d = dst;
    while ((*d++ = *src++)) {}
    return dst;
}

char *strncpy(char *dst, const char *src, size_t n) {
    size_t i = 0;
    for (; i < n && src[i]; i++) dst[i] = src[i];
    for (; i < n; i++) dst[i] = 0;
    return dst;
}

char *strcat(char *dst, const char *src) {
    strcpy(dst + strlen(dst), src);
    return dst;
}

char *strncat(char *dst, const char *src, size_t n) {
    char *d = dst + strlen(dst);
    while (n-- && *src) *d++ = *src++;
    *d = 0;
    return dst;
}

int strcmp(const char *a, const char *b) {
    while (*a && *a == *b) a++, b++;
    return (uint8_t)*a - (uint8_t)*b;
}

int strncmp(const char *a, const char *b, size_t n) {
    for (; n; n--, a++, b++)
        if (*a != *b || !*a) return (uint8_t)*a - (uint8_t)*b;
    return 0;
}

int strncasecmp(const char *a, const char *b, size_t n) {
    for (; n; n--, a++, b++) {
        int x = tolower((uint8_t)*a), y = tolower((uint8_t)*b);
        if (x != y || !x) return x - y;
    }
    return 0;
}

int strcasecmp(const char *a, const char *b) { return strncasecmp(a, b, (size_t)-1); }

char *strchr(const char *s, int c) {
    for (;; s++) {
        if (*s == (char)c) return (char *)s;
        if (!*s) return NULL;
    }
}

char *strrchr(const char *s, int c) {
    const char *r = NULL;
    for (;; s++) {
        if (*s == (char)c) r = s;
        if (!*s) return (char *)r;
    }
}

char *strstr(const char *hay, const char *needle) {
    size_t n = strlen(needle);
    for (; *hay; hay++)
        if (!strncmp(hay, needle, n)) return (char *)hay;
    return n ? NULL : (char *)hay;
}

char *strdup(const char *s) {
    size_t n = strlen(s) + 1;
    char *d = malloc(n);
    return d ? memcpy(d, s, n) : NULL;
}

/* ---- ctype.h ---- */

int isspace(int c) { return c == ' ' || (c >= '\t' && c <= '\r'); }
int isdigit(int c) { return c >= '0' && c <= '9'; }
int isupper(int c) { return c >= 'A' && c <= 'Z'; }
int islower(int c) { return c >= 'a' && c <= 'z'; }
int isalpha(int c) { return isupper(c) || islower(c); }
int isalnum(int c) { return isalpha(c) || isdigit(c); }
int isprint(int c) { return c >= 0x20 && c < 0x7f; }
int isxdigit(int c) { return isdigit(c) || ((c | 32) >= 'a' && (c | 32) <= 'f'); }
int toupper(int c) { return islower(c) ? c - 32 : c; }
int tolower(int c) { return isupper(c) ? c + 32 : c; }

/* ---- stdlib.h ---- */

/* First-fit free list, address ordered, coalescing on free. Heap runs from the end of .bss to
 * 1 MB below the stack top. Every block is 8-byte aligned; `size` includes the header. */
typedef struct Block {
    size_t size;
    struct Block *next;
} Block;
extern char __bss_end[];
static Block *free_list;
static char *heap_brk;

void *malloc(size_t n) {
    size_t need = ((n + 7) & ~(size_t)7) + sizeof(Block);
    if (n > RAM_TOP) return NULL;
    for (Block **pp = &free_list; *pp; pp = &(*pp)->next) {
        Block *b = *pp;
        if (b->size < need) continue;
        if (b->size - need >= 2 * sizeof(Block)) {
            Block *rest = (Block *)((char *)b + need);
            rest->size = b->size - need;
            rest->next = b->next;
            *pp = rest;
            b->size = need;
        } else {
            *pp = b->next;
        }
        return b + 1;
    }
    if (!heap_brk) heap_brk = (char *)(((uintptr_t)__bss_end + 7) & ~(uintptr_t)7);
    if ((uintptr_t)heap_brk + need > RAM_TOP - STACK_RESERVE) return NULL;
    Block *b = (Block *)heap_brk;
    heap_brk += need;
    b->size = need;
    return b + 1;
}

void free(void *p) {
    if (!p) return;
    Block *b = (Block *)p - 1, *prev = NULL, *next = free_list;
    while (next && next < b) prev = next, next = next->next;
    b->next = next;
    if (next && (char *)b + b->size == (char *)next) {
        b->size += next->size;
        b->next = next->next;
    }
    if (prev && (char *)prev + prev->size == (char *)b) {
        prev->size += b->size;
        prev->next = b->next;
    } else if (prev) {
        prev->next = b;
    } else {
        free_list = b;
    }
}

void *calloc(size_t n, size_t size) {
    if (size && n > (size_t)-1 / size) return NULL;
    void *p = malloc(n * size);
    return p ? memset(p, 0, n * size) : NULL;
}

void *realloc(void *p, size_t n) {
    if (!p) return malloc(n);
    size_t have = ((Block *)p - 1)->size - sizeof(Block);
    if (n <= have) return p;
    void *q = malloc(n);
    if (q) {
        memcpy(q, p, have);
        free(p);
    }
    return q;
}

long strtol(const char *s, char **end, int base) {
    const char *p = s;
    while (isspace((uint8_t)*p)) p++;
    int neg = *p == '-';
    if (*p == '-' || *p == '+') p++;
    if ((base == 0 || base == 16) && p[0] == '0' && (p[1] | 32) == 'x' && isxdigit((uint8_t)p[2]))
        p += 2, base = 16;
    else if (base == 0)
        base = *p == '0' ? 8 : 10;
    const char *digits = p;
    unsigned long v = 0;
    for (;; p++) {
        int c = (uint8_t)*p, d = isdigit(c) ? c - '0' : isalpha(c) ? (c | 32) - 'a' + 10 : 99;
        if (d >= base) break;
        v = v * base + d;
    }
    if (end) *end = (char *)(p == digits ? s : p);
    return neg ? -(long)v : (long)v;
}

int atoi(const char *s) { return (int)strtol(s, NULL, 10); }

double atof(const char *s) {
    while (isspace((uint8_t)*s)) s++;
    double sign = *s == '-' ? -1 : 1, v = 0, scale = 1;
    if (*s == '-' || *s == '+') s++;
    for (; isdigit((uint8_t)*s); s++) v = v * 10 + (*s - '0');
    if (*s == '.')
        for (s++; isdigit((uint8_t)*s); s++) v += (*s - '0') * (scale /= 10);
    return sign * v;
}

int abs(int x) { return x < 0 ? -x : x; }
double fabs(double x) {
    union { double d; uint64_t bits; } v = {x};
    v.bits &= ~(1ull << 63);
    return v.d;
}

_Noreturn void exit(int code) {
    HALT = (uint32_t)code;
    for (;;) {}
}

void __assert_fail(const char *expr, const char *file, int line) {
    printf("assert failed: %s (%s:%d)\n", expr, file, line);
    exit(134);
}

char *getenv(const char *name) { (void)name; return NULL; }
int system(const char *cmd) { (void)cmd; return -1; }
int remove(const char *name) { (void)name; return -1; }
int rename(const char *from, const char *to) { (void)from; (void)to; return -1; }
int mkdir(const char *path, unsigned mode) { (void)path; (void)mode; return -1; }

/* ---- stdio.h: files ---- */

enum { CONSOLE_FILE, ROM_FILE, SINK_FILE };
struct FILE {
    int kind;
    uint32_t pos, size;
};
static FILE console = {CONSOLE_FILE, 0, 0};
FILE *stdin = &console, *stdout = &console, *stderr = &console;

static int is_wad(const char *name) {
    size_t n = strlen(name);
    return n >= 4 && !strcasecmp(name + n - 4, ".wad");
}

FILE *fopen(const char *name, const char *mode) {
    int writing = strchr(mode, 'w') || strchr(mode, 'a') || strchr(mode, '+');
    FILE f = {SINK_FILE, 0, 0};
    if (!writing) {
        if (!is_wad(name) || WAD_SIZE == 0) {
            errno = ENOENT;
            return NULL;
        }
        f = (FILE){ROM_FILE, 0, WAD_SIZE};
    }
    FILE *p = malloc(sizeof f);
    if (p) *p = f;
    return p;
}

int fclose(FILE *f) {
    if (f != &console) free(f);
    return 0;
}

size_t fread(void *p, size_t size, size_t n, FILE *f) {
    if (f->kind != ROM_FILE || size == 0 || n == 0 || f->pos >= f->size) return 0;
    size_t left = f->size - f->pos;
    size_t want = n > left / size ? left - left % size : size * n;
    memcpy(p, ROM_BASE + f->pos, want);
    f->pos += want;
    return want / size;
}

int fputc(int c, FILE *f) {
    if (f->kind == CONSOLE_FILE) *CONSOLE = (uint8_t)c;
    return (uint8_t)c;
}
int putchar(int c) { return fputc(c, stdout); }

size_t fwrite(const void *p, size_t size, size_t n, FILE *f) {
    const uint8_t *s = p;
    if (f->kind == ROM_FILE) return 0;
    for (size_t i = 0; i < size * n; i++) fputc(s[i], f);
    return n;
}

int fputs(const char *s, FILE *f) {
    fwrite(s, 1, strlen(s), f);
    return 0;
}

int puts(const char *s) {
    fputs(s, stdout);
    return fputc('\n', stdout);
}

int fseek(FILE *f, long off, int whence) {
    long long base;
    if (whence == SEEK_SET) base = 0;
    else if (whence == SEEK_CUR) base = (long long)f->pos;
    else if (whence == SEEK_END) base = (long long)f->size;
    else return -1;
    long long target = base + (long long)off;
    if (target < 0 || target > (long long)UINT32_MAX) return -1;
    f->pos = (uint32_t)target;
    return 0;
}

long ftell(FILE *f) { return f->pos; }
int fflush(FILE *f) { (void)f; return 0; }

/* ---- stdio.h: formatted output ---- */

typedef struct {
    FILE *f; /* console or sink; NULL = buffer */
    char *buf;
    size_t cap, len;
} Out;

static void put(Out *o, char c) {
    if (o->f)
        fputc(c, o->f);
    else if (o->len + 1 < o->cap)
        o->buf[o->len] = c;
    o->len++;
}

static void pad(Out *o, char c, int n) {
    while (n-- > 0) put(o, c);
}

static int format(Out *o, const char *fmt, va_list ap) {
    for (; *fmt; fmt++) {
        if (*fmt != '%') {
            put(o, *fmt);
            continue;
        }
        int left = 0, zero = 0, plus = 0, space = 0, width = 0, prec = -1, longs = 0;
        for (;; fmt++) {
            if (fmt[1] == '-') left = 1;
            else if (fmt[1] == '0') zero = 1;
            else if (fmt[1] == '+') plus = 1;
            else if (fmt[1] == ' ') space = 1;
            else if (fmt[1] != '#') break;
        }
        fmt++;
        if (*fmt == '*') {
            width = va_arg(ap, int), fmt++;
            if (width < 0) left = 1, width = -width;
        }
        for (; isdigit((uint8_t)*fmt); fmt++) width = width * 10 + *fmt - '0';
        if (*fmt == '.') {
            prec = 0;
            if (*++fmt == '*') prec = va_arg(ap, int), fmt++;
            for (; isdigit((uint8_t)*fmt); fmt++) prec = prec * 10 + *fmt - '0';
        }
        for (; *fmt == 'l' || *fmt == 'h' || *fmt == 'z'; fmt++) longs += *fmt == 'l';

        char tmp[32], *s = tmp;
        int n = 0, neg = 0, is_ptr = 0;
        unsigned long long u = 0;
        unsigned base = 10;
        switch (*fmt) {
        case 's':
            s = va_arg(ap, char *);
            if (!s) s = "(null)";
            while (s[n] && (prec < 0 || n < prec)) n++;
            zero = 0;
            goto emit;
        case 'c':
            tmp[0] = (char)va_arg(ap, int), n = 1, zero = 0;
            goto emit;
        case 'f': case 'g': case 'e': {
            /* ponytail: integer part only; Doom prints floats only into its config file. */
            union { double d; uint64_t bits; } v = {va_arg(ap, double)};
            neg = v.bits >> 63;
            v.bits &= ~(1ull << 63);
            u = (unsigned)(int)v.d;
            break;
        }
        case 'd': case 'i': {
            long long v = longs >= 2 ? va_arg(ap, long long) : va_arg(ap, int);
            neg = v < 0;
            u = neg ? -(unsigned long long)v : (unsigned long long)v;
            break;
        }
        case 'p':
            u = (uintptr_t)va_arg(ap, void *), base = 16, is_ptr = 1;
            break;
        case 'x': case 'X': case 'o': case 'u':
            u = longs >= 2 ? va_arg(ap, unsigned long long) : va_arg(ap, unsigned);
            base = *fmt == 'o' ? 8 : *fmt == 'u' ? 10 : 16;
            break;
        case '\0':
            fmt--;
            continue;
        default:
            put(o, *fmt);
            continue;
        }
        {
            const char *digits = *fmt == 'X' ? "0123456789ABCDEF" : "0123456789abcdef";
            char *e = tmp + sizeof tmp;
            int max_prec = (int)sizeof tmp - 4;
            int clamped_prec = prec > max_prec ? max_prec : prec;
            do *--e = digits[u % base]; while ((u /= base));
            while (tmp + sizeof tmp - e < clamped_prec) *--e = '0';
            if (neg) *--e = '-';
            else if (plus) *--e = '+';
            else if (space) *--e = ' ';
            if (is_ptr) { *--e = 'x'; *--e = '0'; }
            s = e, n = (int)(tmp + sizeof tmp - e);
            if (prec >= 0) zero = 0;
            if (zero && n < width) {
                if (is_ptr) { put(o, *s++); put(o, *s++); n -= 2; width -= 2; }
                else if (neg || plus || space) { put(o, *s++); n--; width--; }
            }
        }
    emit:
        if (!left) pad(o, zero ? '0' : ' ', width - n);
        for (int i = 0; i < n; i++) put(o, s[i]);
        if (left) pad(o, ' ', width - n);
    }
    return (int)o->len;
}

int vsnprintf(char *buf, size_t n, const char *fmt, va_list ap) {
    Out o = {NULL, buf, n, 0};
    format(&o, fmt, ap);
    if (n) buf[o.len < n ? o.len : n - 1] = 0;
    return (int)o.len;
}

int vfprintf(FILE *f, const char *fmt, va_list ap) {
    if (f->kind != CONSOLE_FILE) return 0; /* file writes are no-ops */
    Out o = {f, NULL, 0, 0};
    return format(&o, fmt, ap);
}

#define VA(call)                                                                                 \
    va_list ap;                                                                                  \
    va_start(ap, fmt);                                                                           \
    int r = call;                                                                                \
    va_end(ap);                                                                                  \
    return r

int printf(const char *fmt, ...) { VA(vfprintf(stdout, fmt, ap)); }
int fprintf(FILE *f, const char *fmt, ...) { VA(vfprintf(f, fmt, ap)); }
int sprintf(char *buf, const char *fmt, ...) { VA(vsnprintf(buf, (size_t)INT_MAX, fmt, ap)); }
int snprintf(char *buf, size_t n, const char *fmt, ...) { VA(vsnprintf(buf, n, fmt, ap)); }

/* ---- stdio.h: sscanf (%d %i %u %x %o %s %[^set]; whitespace and literals) ---- */

int sscanf(const char *s, const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    int assigned = 0;
    for (; *fmt; fmt++) {
        if (isspace((uint8_t)*fmt)) {
            while (isspace((uint8_t)*s)) s++;
            continue;
        }
        if (*fmt != '%' || *++fmt == '%') {
            if (*s != *fmt) break;
            s++;
            continue;
        }
        int width = 0;
        for (; isdigit((uint8_t)*fmt); fmt++) width = width * 10 + *fmt - '0';
        if (!width) width = INT_MAX;
        if (*fmt == 's' || *fmt == '[') {
            const char *stop = " \t\n\v\f\r";
            if (*fmt == 's') {
                while (isspace((uint8_t)*s)) s++;
            } else {
                /* only the negated form %[^...] is supported */
                const char *set = fmt + 2;
                fmt = strchr(set + 1, ']');
                if (!fmt) break;
                static char buf[32];
                size_t n = fmt - set < 31 ? fmt - set : 31;
                memcpy(buf, set, n), buf[n] = 0, stop = buf;
            }
            char *d = va_arg(ap, char *);
            const char *start = s;
            while (*s && width-- && !strchr(stop, *s)) *d++ = *s++;
            *d = 0;
            if (s == start) break;
            assigned++;
            continue;
        }
        int base = *fmt == 'd' || *fmt == 'u' ? 10 : *fmt == 'x' ? 16 : *fmt == 'o' ? 8 : 0;
        char *end;
        long v = strtol(s, &end, base);
        if (end == s) break;
        *va_arg(ap, int *) = (int)v;
        s = end;
        assigned++;
    }
    va_end(ap);
    return assigned == 0 && *s == 0 ? EOF : assigned;
}
