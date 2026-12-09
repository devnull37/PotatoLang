#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
typedef struct { int64_t x, y; } Point;
__attribute__((noinline)) int64_t points(int64_t n) {
    int64_t total = 0;
    for (int64_t i = 0; i < n; ++i) {
        Point p = { i, i * 2 };
        int64_t pair[2] = { p.x, p.y };
        total += pair[0] + pair[1];
    }
    return total;
}
int main(int argc, char **argv) { printf("%lld\n", (long long)points(argc > 1 ? atoll(argv[1]) : 10000000)); }
