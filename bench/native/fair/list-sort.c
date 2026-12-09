#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
#include <math.h>
/* Specialized in-place introsort: the comparison is inlined (not qsort's function-pointer
   callback), the same standard of peer as Rust's sort_unstable. */
static void insertion(int64_t*a,long n){for(long i=1;i<n;i++){int64_t v=a[i];long j=i;while(j>0&&a[j-1]>v){a[j]=a[j-1];j--;}a[j]=v;}}
static void sift(int64_t*a,long root,long n){for(;;){long c=2*root+1;if(c>=n)return;if(c+1<n&&a[c+1]>a[c])c++;if(a[root]>=a[c])return;int64_t t=a[root];a[root]=a[c];a[c]=t;root=c;}}
static void heapsort_(int64_t*a,long n){for(long i=n/2-1;i>=0;i--)sift(a,i,n);for(long e=n-1;e>0;e--){int64_t t=a[0];a[0]=a[e];a[e]=t;sift(a,0,e);}}
static void introsort(int64_t*a,long n,int depth){
  while(n>24){
    if(!depth--){heapsort_(a,n);return;}
    long m=n/2;int64_t x=a[0],y=a[m],z=a[n-1];int64_t p=x<y?(y<z?y:(x<z?z:x)):(x<z?x:(y<z?z:y));
    long i=0,j=n-1;
    for(;;){while(a[i]<p)i++;while(a[j]>p)j--;if(i>=j)break;int64_t t=a[i];a[i]=a[j];a[j]=t;i++;j--;}
    long left=j+1;
    if(left<n-left){introsort(a,left,depth);a+=left;n-=left;}else{introsort(a+left,n-left,depth);n=left;}
  }
  insertion(a,n);
}
int main(){long long N;if(scanf("%lld",&N)!=1)return 2;long n=N;int64_t*xs=malloc(n*8);for(int64_t i=0;i<n;i++)xs[i]=(i*7919)%1000003;introsort(xs,n,2*(64-__builtin_clzl(n)));int64_t s=0;for(int i=0;i<n;i++)s+=xs[i];printf("%lld\n",(long long)(s+xs[0]+xs[n-1]));free(xs);}
