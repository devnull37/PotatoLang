#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
/* Same checked-add semantics as ptl: overflow aborts. */
int64_t fib(int64_t n){if(n<2)return n;int64_t a=fib(n-1),b=fib(n-2),r;if(__builtin_add_overflow(a,b,&r))abort();return r;}int main(){long long n;if(scanf("%lld",&n)!=1)return 2;printf("%lld\n",(long long)fib(n));}
