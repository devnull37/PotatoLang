#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
#include <math.h>
int64_t fib(int64_t n){return n<2?n:fib(n-1)+fib(n-2);}int main(){long long n;if(scanf("%lld",&n)!=1)return 2;printf("%lld\n",(long long)fib(n));}
