#include "libyukon.h"
#include <stdio.h>
int main(void) {
    printf("%lld %.1f\n", (long long)ptl_add(20, 22), ptl_scale(2.5, 4.0));
    char *greeting = ptl_greet("C");
    puts(greeting);
    ptl_ffi_string_free(greeting);
    return 0;
}
