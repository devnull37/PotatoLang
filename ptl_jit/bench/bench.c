// C equivalents of examples/bench.rs. Build: gcc -O2 bench.c -o bench_c [-DCHECKED]
// -DCHECKED adds the same overflow / finiteness checks the ptl JIT performs.
#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <math.h>
#include <time.h>

static double now_ms(void) {
    struct timespec ts; clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec * 1e3 + ts.tv_nsec / 1e6;
}

#ifdef CHECKED
static void die(int line) { fprintf(stderr, "overflow at line %d\n", line); exit(1); }
static inline int64_t add(int64_t a, int64_t b, int line) { int64_t r; if (__builtin_add_overflow(a, b, &r)) die(line); return r; }
static inline int64_t sub(int64_t a, int64_t b, int line) { int64_t r; if (__builtin_sub_overflow(a, b, &r)) die(line); return r; }
static inline int64_t mul(int64_t a, int64_t b, int line) { int64_t r; if (__builtin_mul_overflow(a, b, &r)) die(line); return r; }
static inline double fin(double x, int line) { if (!(fabs(x) < INFINITY)) die(line); return x; }
#else
#define add(a, b, l) ((a) + (b))
#define sub(a, b, l) ((a) - (b))
#define mul(a, b, l) ((a) * (b))
#define fin(x, l) (x)
#endif

__attribute__((noipa)) int64_t fib(int64_t n) {
    if (n < 2) return n;
    return add(fib(sub(n, 1, 4)), fib(sub(n, 2, 4)), 4);
}

__attribute__((noipa)) int64_t intloop(int64_t n) {
    int64_t s = 0;
    for (int64_t i = 0; i < n; i++) s = add(add(s, mul(i, i, 9) % 7, 9), i, 9);
    return s;
}

__attribute__((noipa)) double floatloop(int64_t n) {
    double s = 0.0, sign = 1.0;
    for (int64_t i = 0; i < n; i++) {
        double d = fin(fin(2.0 * (double)i, 15) + 1.0, 15);
        if (d == 0.0) exit(2);
        s = fin(s + fin(sign / d, 15), 15);
        sign = -sign;
    }
    return fin(4.0 * s, 17);
}

int main(int argc, char **argv) {
    int64_t n = argc > 1 ? atoll(argv[1]) : 100000000;  // runtime value: no constant folding
    int64_t fn = argc > 2 ? atoll(argv[2]) : 35;
    double best[3] = {1e30, 1e30, 1e30};
    int64_t r0 = 0, r1 = 0; double r2 = 0;
    for (int k = 0; k < 5; k++) {
        double t = now_ms(); r0 = fib(fn); t = now_ms() - t; if (t < best[0]) best[0] = t;
        t = now_ms(); r1 = intloop(n); t = now_ms() - t; if (t < best[1]) best[1] = t;
        t = now_ms(); r2 = floatloop(n); t = now_ms() - t; if (t < best[2]) best[2] = t;
    }
    printf("fib(35)         = %-22lld %8.1f ms\n", (long long)r0, best[0]);
    printf("intloop(100M)   = %-22lld %8.1f ms\n", (long long)r1, best[1]);
    printf("floatloop(100M) = %-22.17g %8.1f ms\n", r2, best[2]);
    return 0;
}
