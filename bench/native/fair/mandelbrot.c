#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
#include <math.h>
int main(){long long N;if(scanf("%lld",&N)!=1)return 2;int n=(int)N,count=0;for(int y=0;y<n;y++){double ci=2.0*y/n-1.0;for(int x=0;x<n;x++){double cr=2.0*x/n-1.5,zr=0,zi=0;int k=0;while(k<50&&zr*zr+zi*zi<=4){double r=zr*zr-zi*zi+cr;zi=2*zr*zi+ci;zr=r;k++;}if(k==50)count++;}}printf("%d\n",count);}
