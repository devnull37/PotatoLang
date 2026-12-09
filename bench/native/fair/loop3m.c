#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
#include <math.h>
int64_t work(int64_t n){int64_t a=0;for(int64_t i=0;i<n;i++)a=(a+i*7)%1000003;return a;}int main(){long long n;if(scanf("%lld",&n)!=1)return 2;printf("%lld\n",(long long)work(n));}
