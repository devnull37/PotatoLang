#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
#include <math.h>
typedef struct {int64_t x,y;} Point;__attribute__((noinline)) int64_t points(int64_t n){int64_t s=0;for(int64_t i=0;i<n;i++){Point p={i,i*2};int64_t pair[2]={p.x,p.y};s+=pair[0]+pair[1];}return s;}int main(){long long n;if(scanf("%lld",&n)!=1)return 2;printf("%lld\n",(long long)points(n));}
