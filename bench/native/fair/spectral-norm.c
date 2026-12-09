#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
#include <math.h>
double a(int i,int j){int n=i+j;return 1.0/(n*(n+1)/2+i+1);}void multiply(const double*restrict u,double*restrict v,int n,int transpose){for(int i=0;i<n;i++){double s=0;for(int j=0;j<n;j++)s+=(transpose?a(j,i):a(i,j))*u[j];v[i]=s;}}int main(){long long N;if(scanf("%lld",&N)!=1)return 2;int n=(int)N;double*u=malloc(n*8),*v=calloc(n,8),*t=malloc(n*8);for(int i=0;i<n;i++)u[i]=1;for(int k=0;k<10;k++){multiply(u,t,n,0);multiply(t,v,n,1);multiply(v,t,n,0);multiply(t,u,n,1);}double uv=0,vv=0;for(int i=0;i<n;i++){uv+=u[i]*v[i];vv+=v[i]*v[i];}printf("%.9f\n",sqrt(uv/vv));free(u);free(v);free(t);}
