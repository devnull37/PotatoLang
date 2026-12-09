#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
static int64_t blend(int64_t x, int64_t y) { return x * 3 + y; }
__attribute__((noinline)) int64_t inline_loop(int64_t n) {
    int64_t total = 0;
    for (int64_t i = 0; i < n; ++i) total += blend(i, 7);
    return total;
}
int main(int argc, char **argv) { printf("%lld\n", (long long)inline_loop(argc > 1 ? atoll(argv[1]) : 10000000)); }
