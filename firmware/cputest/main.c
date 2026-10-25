/*
 * CPU torture test for differential verification of the twin's Cortex-M4
 * core against QEMU. Pure computation (no peripherals, no timing), results
 * reported through ARM semihosting. Exercises: data processing with all
 * shift forms, IT blocks, multiply/divide (32/64-bit, libgcc helpers),
 * bitfield ops, saturation, halfword DSP multiplies, LDM/STM/LDRD/STRD,
 * table branches, indirect calls, recursion and an SVC exception.
 */
#include <stdint.h>

static int semihost(int op, const void *arg) {
    register int r0 __asm("r0") = op;
    register const void *r1 __asm("r1") = arg;
    __asm volatile("bkpt 0xAB" : "+r"(r0) : "r"(r1) : "memory");
    return r0;
}

static void puts_sh(const char *s) { semihost(0x04, s); }

static void exit_sh(int code) {
    uint32_t block[2] = {0x20026, (uint32_t)code};
    semihost(0x20, block);
    for (;;) {}
}

static char *hex32(char *p, uint32_t v) {
    for (int i = 28; i >= 0; i -= 4) {
        *p++ = "0123456789abcdef"[(v >> i) & 0xF];
    }
    return p;
}

/* ---------------------------------------------------------------- tests */

static uint32_t lcg_state = 12345;
static uint32_t lcg(void) {
    lcg_state = lcg_state * 1664525u + 1013904223u;
    return lcg_state;
}

static uint32_t t_crc32(void) {
    uint8_t buf[256];
    for (int i = 0; i < 256; i++) {
        buf[i] = (uint8_t)lcg();
    }
    uint32_t crc = 0xFFFFFFFFu;
    for (int i = 0; i < 256; i++) {
        crc ^= buf[i];
        for (int k = 0; k < 8; k++) {
            crc = (crc >> 1) ^ (0xEDB88320u & (uint32_t)-(int32_t)(crc & 1));
        }
    }
    return ~crc;
}

static uint32_t t_sieve(void) {
    static uint8_t composite[2000];
    uint32_t count = 0, sum = 0;
    for (uint32_t i = 2; i < 2000; i++) {
        if (!composite[i]) {
            count++;
            sum += i;
            for (uint32_t j = i * i; j < 2000; j += i) {
                composite[j] = 1;
            }
        }
    }
    return (count << 16) ^ sum;
}

static void quicksort(int32_t *a, int lo, int hi) {
    while (lo < hi) {
        int32_t pivot = a[(lo + hi) / 2];
        int i = lo, j = hi;
        while (i <= j) {
            while (a[i] < pivot) i++;
            while (a[j] > pivot) j--;
            if (i <= j) {
                int32_t t = a[i];
                a[i] = a[j];
                a[j] = t;
                i++;
                j--;
            }
        }
        if (j - lo < hi - i) {
            quicksort(a, lo, j);
            lo = i;
        } else {
            quicksort(a, i, hi);
            hi = j;
        }
    }
}

static uint32_t t_sort(void) {
    int32_t a[128];
    for (int i = 0; i < 128; i++) {
        a[i] = (int32_t)lcg() >> 7;
    }
    quicksort(a, 0, 127);
    uint32_t h = 0;
    for (int i = 0; i < 128; i++) {
        h = h * 31u + (uint32_t)a[i];
        if (i && a[i - 1] > a[i]) {
            return 0xBAD;
        }
    }
    return h;
}

static uint32_t t_div64(void) {
    uint64_t acc = 0x0123456789ABCDEFull;
    int64_t sacc = -0x0FEDCBA987654321ll;
    for (int i = 1; i < 40; i++) {
        uint64_t d = (uint64_t)lcg() | 1;
        acc = acc / d + acc % d + (acc << 3);
        sacc = sacc / (int64_t)(int32_t)(lcg() | 1) + sacc * 3;
    }
    return (uint32_t)(acc ^ (acc >> 32) ^ (uint64_t)sacc ^ ((uint64_t)sacc >> 29));
}

static uint32_t t_div32(void) {
    uint32_t h = 0;
    for (int i = 0; i < 200; i++) {
        int32_t a = (int32_t)lcg(), b = (int32_t)(lcg() >> (i % 31)) | 1;
        if (i % 7 == 0) b = -b;
        h += (uint32_t)(a / b) ^ (uint32_t)(a % b);
        uint32_t ua = lcg(), ub = (lcg() >> (i % 29)) | 1;
        h ^= ua / ub + ua % ub;
    }
    return h;
}

struct packed {
    uint32_t a : 3, b : 7, c : 11, d : 5, e : 6;
};

static uint32_t t_bitfield(void) {
    volatile struct packed p = {0};
    uint32_t h = 0;
    for (int i = 0; i < 100; i++) {
        uint32_t r = lcg();
        p.a = r;
        p.b = r >> 3;
        p.c = r >> 7;
        p.d = r >> 11;
        p.e = r >> 13;
        h = (h << 5 | h >> 27) ^ (p.a + p.b * 3u + p.c * 5u + p.d * 7u + p.e * 11u);
        h ^= __builtin_clz(r | 1) + __builtin_ctz(r | 0x80000000u) + (uint32_t)__builtin_popcount(r);
        h += __builtin_bswap32(r) ^ (uint32_t)__builtin_bswap16((uint16_t)r);
    }
    return h;
}

static inline int32_t ssat12(int32_t v) {
    int32_t r;
    __asm("ssat %0, #12, %1" : "=r"(r) : "r"(v));
    return r;
}

static inline uint32_t usat10(int32_t v) {
    uint32_t r;
    __asm("usat %0, #10, %1, asr #2" : "=r"(r) : "r"(v));
    return r;
}

static uint32_t t_dsp(void) {
    int16_t x[64], y[64];
    for (int i = 0; i < 64; i++) {
        x[i] = (int16_t)lcg();
        y[i] = (int16_t)(lcg() >> 16);
    }
    int32_t acc = 0;
    int64_t acc64 = 0;
    for (int i = 0; i < 64; i++) {
        acc += (int32_t)x[i] * y[i];
        acc64 += (int64_t)((int32_t)lcg()) * (int32_t)lcg();
        acc ^= ssat12(acc >> 4) + (int32_t)usat10(acc);
    }
    uint32_t mulhi = (uint32_t)(((uint64_t)lcg() * lcg()) >> 32);
    return (uint32_t)acc ^ (uint32_t)acc64 ^ (uint32_t)(acc64 >> 32) ^ mulhi;
}

static uint32_t classify(uint32_t v) {
    switch (v % 12) {
    case 0: return v * 3;
    case 1: return v ^ 0x55;
    case 2: return v >> 3;
    case 3: return v + 0x1234;
    case 4: return ~v;
    case 5: return v << 7;
    case 6: return v - 99;
    case 7: return v | 0xF0F0;
    case 8: return v & 0x0FF0;
    case 9: return v * v;
    case 10: return (v >> 16) | (v << 16);
    default: return v / 3;
    }
}

static uint32_t t_switch(void) {
    uint32_t h = 0;
    for (int i = 0; i < 300; i++) {
        h = h * 17u + classify(lcg());
    }
    return h;
}

typedef uint32_t (*op_t)(uint32_t, uint32_t);
static uint32_t op_add(uint32_t a, uint32_t b) { return a + b; }
static uint32_t op_xor(uint32_t a, uint32_t b) { return a ^ b; }
static uint32_t op_rot(uint32_t a, uint32_t b) { return (a << (b & 31)) | (a >> ((32 - (b & 31)) & 31)); }
static uint32_t op_sub(uint32_t a, uint32_t b) { return a - b; }

static uint32_t fib(uint32_t n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); }

static uint32_t t_calls(void) {
    static const op_t ops[4] = {op_add, op_xor, op_rot, op_sub};
    uint32_t h = fib(15);
    for (int i = 0; i < 200; i++) {
        h = ops[lcg() & 3](h, lcg());
    }
    return h;
}

static uint32_t t_memory(void) {
    uint64_t src[32], dst[32];
    uint8_t bytes[67];
    for (int i = 0; i < 32; i++) {
        src[i] = ((uint64_t)lcg() << 32) | lcg();
    }
    for (int i = 0; i < 32; i++) {
        dst[31 - i] = src[i] + src[(i + 1) & 31];
    }
    for (int i = 0; i < 67; i++) {
        bytes[i] = (uint8_t)(dst[i % 32] >> (i % 8));
    }
    uint32_t h = 0;
    /* Unaligned word loads through a byte buffer. */
    for (int i = 0; i < 60; i += 3) {
        uint32_t w;
        __builtin_memcpy(&w, &bytes[i + 1], 4);
        h ^= w + (uint32_t)(dst[i % 32] >> 13);
    }
    return h;
}

static volatile uint32_t svc_seen;

void SVC_Handler(void) {
    svc_seen += 0x1111;
}

static uint32_t t_svc(void) {
    for (int i = 0; i < 3; i++) {
        __asm volatile("svc #7" ::: "memory");
    }
    return svc_seen;
}

/* ---------------------------------------------------------------- main */

typedef struct {
    const char *name;
    uint32_t (*fn)(void);
} test_t;

static const test_t TESTS[] = {
    {"crc32", t_crc32}, {"sieve", t_sieve}, {"sort", t_sort}, {"div64", t_div64}, {"div32", t_div32},
    {"bitfield", t_bitfield}, {"dsp", t_dsp}, {"switch", t_switch}, {"calls", t_calls}, {"memory", t_memory},
    {"svc", t_svc},
};

int main(void) {
    static uint32_t results[sizeof TESTS / sizeof TESTS[0]];
    const int n = (int)(sizeof TESTS / sizeof TESTS[0]);
    for (int i = 0; i < n; i++) {
        results[i] = TESTS[i].fn();
    }
    /* Reporting happens only after all computation so lockstep comparison
     * can stop at the first semihosting call. */
    char line[48];
    for (int i = 0; i < n; i++) {
        char *p = line;
        for (const char *s = TESTS[i].name; *s; s++) *p++ = *s;
        *p++ = '=';
        p = hex32(p, results[i]);
        *p++ = '\n';
        *p = 0;
        puts_sh(line);
    }
    puts_sh("cputest: done\n");
    exit_sh(0);
    return 0;
}
