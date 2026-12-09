#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
#include <math.h>
int main(){long long steps;if(scanf("%lld",&steps)!=1)return 2;double x[]={0,1,-1,0,0},y[]={0,0,0,1,-1},vx[]={0,0,0,-0.5,0.5},vy[]={0,0.5,-0.5,0,0};for(long long k=0;k<steps;k++){for(int i=0;i<5;i++)for(int j=i+1;j<5;j++){double dx=x[i]-x[j],dy=y[i]-y[j],d2=dx*dx+dy*dy+0.01,mag=0.001/(d2*sqrt(d2));vx[i]-=dx*mag;vx[j]+=dx*mag;vy[i]-=dy*mag;vy[j]+=dy*mag;}for(int i=0;i<5;i++){x[i]+=0.001*vx[i];y[i]+=0.001*vy[i];}}double e=0;for(int i=0;i<5;i++)e+=x[i]*x[i]+y[i]*y[i];printf("%.9f\n",e);}
