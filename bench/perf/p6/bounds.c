#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
__attribute__((noinline)) int64_t scan(const int64_t *xs, int64_t n, int64_t repeats) {
    int64_t total = 0;
    for (int64_t k = 0; k < repeats; ++k)
        for (int64_t i = 0; i < n; ++i) total += xs[i];
    return total;
}
int main(void) {
    int64_t *xs = malloc(100000 * sizeof(*xs));
    for (int64_t i = 0; i < 100000; ++i) xs[i] = 1;
    printf("%lld\n", (long long)scan(xs, 100000, 100));
    free(xs);
}
