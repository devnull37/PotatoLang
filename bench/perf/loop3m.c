#include <stdio.h>
#include <stdint.h>
int main(void) {
    int64_t acc = 0;
    for (int64_t i = 0; i < 3000000; ++i) acc = (acc + i * 7) % 1000003;
    printf("%lld\n", (long long)acc);
}
