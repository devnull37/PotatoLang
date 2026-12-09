#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
__attribute__((noinline)) double sum_floats(int64_t n) {
    double total = 0;
    for (int64_t i = 0; i < n; ++i) total += (double)i * 0.125 + 0.5;
    return total;
}
int main(int argc, char **argv) { printf("%.1f\n", sum_floats(argc > 1 ? atoll(argv[1]) : 10000000)); }
