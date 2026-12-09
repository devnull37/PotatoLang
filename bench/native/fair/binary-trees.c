#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
#include <math.h>
int64_t check(const int64_t*t,int64_t n,int64_t i){if(i>=n)return 0;return t[i]+check(t,n,i*2+1)+check(t,n,i*2+2);}int main(){long long d,it;if(scanf("%lld %lld",&d,&it)!=2)return 2;int64_t s=0,n=(1LL<<(d+1))-1;for(long long k=0;k<it;k++){int64_t*t=malloc(n*8);for(int i=0;i<n;i++)t[i]=1;s+=check(t,n,0);free(t);}printf("%lld\n",(long long)s);}
