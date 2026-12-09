#include "common.h"
int main(int argc,char **argv){assert(argc==3);I n=strtoll(argv[1],0,10),seed=strtoll(argv[2],0,10);assert(n>=1&&n<=10000000&&seed>=0&&seed<139968);printf("%lld\n",(long long)reverse_complement(n,seed));return 0;}
