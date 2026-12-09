/* Yukon checked scalar and ownership ABI. GCC's optimizer sees the numeric helpers. */
#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>
#include <math.h>
#include <limits.h>
#include <string.h>
#include <setjmp.h>
typedef struct List { int64_t rc,len,cap; const void *info; } List;
typedef struct Tensor { int64_t rc; uint32_t dtype,rank; void *data; const int64_t *shape,*strides; void *drop,*owner; } Tensor;
typedef struct Context { void *rt; jmp_buf trap; uint32_t depth; bool float_fault; } Context;
extern int ptl_aot_run(const char*,size_t,const char*,int(*)(void*,uint32_t,const uint64_t*,uint64_t*,uint32_t),const unsigned char*,size_t,uint32_t);
extern uint64_t ptl_aot_host(void*,uint32_t,const uint64_t*);
extern bool ptl_aot_failed(void*);
extern void ptl_aot_guard(void*,uint32_t,const uint64_t*);
extern List *ptl_aot_list_new(void*,uint32_t,int64_t) __attribute__((malloc));
extern List *ptl_aot_unique(void*,List*,bool);
extern void ptl_aot_list_drop(List*);
extern void ptl_aot_handle_retain(void*),ptl_aot_handle_drop(void*),ptl_aot_tensor_drop(Tensor*);
extern void *ptl_aot_string(const char*,size_t);
extern double ptl_aot_truediv(int64_t,int64_t),ptl_aot_pow(void*,double,double);
extern double ptl_aot_hypot(double,double),ptl_aot_float_special(void*,double,double,bool);
extern int ptl_aot_cmp(int64_t,double);
static inline void fault(Context *c) { longjmp(c->trap,1); }
static inline void check(Context *c) { if (__builtin_expect(ptl_aot_failed(c->rt),0)) fault(c); }
static inline uint64_t bits(double x) { uint64_t r; memcpy(&r,&x,8); return r; }
static inline double number(uint64_t x) { double r; memcpy(&r,&x,8); return r; }
static inline int64_t add(Context*c,int64_t a,int64_t b) { int64_t r; if(__builtin_add_overflow(a,b,&r)) fault(c); return r; }
static inline int64_t sub(Context*c,int64_t a,int64_t b) { int64_t r; if(__builtin_sub_overflow(a,b,&r)) fault(c); return r; }
static inline int64_t mul(Context*c,int64_t a,int64_t b) { int64_t r; if(__builtin_mul_overflow(a,b,&r)) fault(c); return r; }
static inline int64_t neg(Context*c,int64_t a) { return sub(c,0,a); }
/* Overflow results are defined modulo 2^64 by GCC's builtins, never signed UB. */
static inline int64_t dadd(bool *bad,int64_t a,int64_t b) { int64_t r; *bad|=__builtin_add_overflow(a,b,&r); return r; }
static inline int64_t dsub(bool *bad,int64_t a,int64_t b) { int64_t r; *bad|=__builtin_sub_overflow(a,b,&r); return r; }
static inline int64_t dmul(bool *bad,int64_t a,int64_t b) { int64_t r; *bad|=__builtin_mul_overflow(a,b,&r); return r; }
static inline void int_check(Context*c,bool bad) { if(__builtin_expect(bad,0)) fault(c); }
static inline void float_check(Context*c) { if(__builtin_expect(c->float_fault,0)) fault(c); }
/* Unlike hardware fenv flags, this obligation survives GCC folding, dead-value
   elimination and scheduling. Closed finite-input graphs use branchless flags;
   graphs with explicit nonfinite inputs/unknown imports keep ptl_finite. */
static inline double dfinite(bool*bad,double r,double a,double b) { *bad|=!isfinite(r); return r; }
static inline int64_t idiv(Context*c,int64_t a,int64_t b) { if(b==0 || (a==INT64_MIN && b==-1)) fault(c); int64_t q=a/b,r=a%b; return q-((r!=0)&&((r<0)!=(b<0))); }
static inline int64_t imod(Context*c,int64_t a,int64_t b) { if(b==0) fault(c); if(a==INT64_MIN && b==-1) fault(c); int64_t r=a%b; return r!=0 && ((r<0)!=(b<0)) ? r+b:r; }
static inline int64_t ipow(Context*c,int64_t a,int64_t b) { if(b<0) fault(c); int64_t r=1; while(b) { if(b&1) r=mul(c,r,a); b>>=1; if(b) a=mul(c,a,a); } return r; }
static inline int64_t shl(Context*c,int64_t a,int64_t b) { if(b<0) fault(c); if(b>=64) { if(a) fault(c); return 0; } __int128 r=(__int128)a*(((__int128)1)<<b); if(r<INT64_MIN || r>INT64_MAX) fault(c); return (int64_t)r; }
static inline int64_t shr(Context*c,int64_t a,int64_t b) { if(b<0) fault(c); return b>=64 ? -(a<0):a>>b; }
static inline double ptl_finite(Context*c,double r,double a,double b) { if(isnan(r) || (isinf(r)&&isfinite(a)&&isfinite(b))) fault(c); return r; }
static inline double fdiv(Context*c,double a,double b) { if(b==0) fault(c); return ptl_finite(c,a/b,a,b); }
static inline double true_div(Context*c,int64_t a,int64_t b) { if(b==0) fault(c); if(a>=-9007199254740992LL && a<=9007199254740992LL && b>=-9007199254740992LL && b<=9007199254740992LL) return (double)a/(double)b; return ptl_aot_truediv(a,b); }
static inline double fmodulo(Context*c,double a,double b) { if(b==0) fault(c); if(!isfinite(a)||!isfinite(b)) { double r=ptl_aot_float_special(c->rt,a,b,false); check(c); return r; } double r=fmod(a,b); if(r && ((r<0)!=(b<0))) r+=b; else if(!r) r=copysign(0,b); return ptl_finite(c,r,a,b); }
static inline double ffloor(Context*c,double a,double b) { if(b==0) fault(c); if(!isfinite(a)||!isfinite(b)) { double r=ptl_aot_float_special(c->rt,a,b,true); check(c); return r; } double r=fmod(a,b),q=(a-r)/b; if(r && ((r<0)!=(b<0))) q-=1; double f=q==0 ? copysign(0,a/b):floor(q); if(q-f>0.5) f+=1; return ptl_finite(c,f,a,b); }
static inline int64_t to_int(Context*c,double a) { if(!(a>=-9223372036854775808.0 && a<9223372036854775808.0)) fault(c); return (int64_t)a; }
static inline int64_t index_at(Context*c,int64_t i,int64_t n) { if(i<0) i+=n; if((uint64_t)i>=(uint64_t)n) fault(c); return i; }
static inline int64_t index_positive(Context*c,int64_t i,int64_t n) { if((uint64_t)i>=(uint64_t)n) fault(c); return i; }
static inline List *unique(Context*c,List*p,bool grow) { if(p->rc==1 && (!grow || p->len<p->cap)) return p; p=ptl_aot_unique(c->rt,p,grow); check(c); return p; }
static inline List *new_list(Context*c,uint32_t t,int64_t n) { List*p=ptl_aot_list_new(c->rt,t,n); check(c); p->rc=1; p->len=p->cap=n>0?n:0; return p; }
static inline int64_t copy_i(int64_t v){return v;}
static inline void drop_i(int64_t v){}
static inline bool eq_i(int64_t a,int64_t b){return a==b;}
static inline double copy_f(double v){return v;}
static inline void drop_f(double v){}
static inline bool eq_f(double a,double b){return a==b;}
static inline bool copy_b(bool v){return v;}
static inline void drop_b(bool v){}
static inline bool eq_b(bool a,bool b){return a==b;}
static int64_t fn0(Context*c,uint32_t depth,int64_t l0);
static void fn1(Context*c,uint32_t depth);
static int64_t fn0(Context*c,uint32_t depth,int64_t l0){if(depth>1001)fault(c);
bool overflow=false;
bool bounded=(l0>=0&&l0<=INT64_C(1000000000));
int64_t l1={0};
bool l2={0};
int64_t l3={0};
int64_t l4={0};
int64_t l5={0};
int64_t l6={0};
bool live0=true;
bool live1=false;
bool live2=false;
bool live3=false;
bool live4=false;
bool live5=false;
bool live6=false;
{int64_t v0=l0; l1=v0;live1=true;}
{bool v1=true;drop_b(l2); l2=v1;live2=true;}
if(copy_b(l2)){{int64_t v2=INT64_C(2);drop_i(l3); l3=v2;live3=true;}
{bool v3=({ int64_t v4=copy_i(l1); int64_t v5=copy_i(l3); bool v6=(v4 < v5); drop_i(v4); drop_i(v5); v6; });drop_b(l2); l2=v3;live2=true;}
}else{}
if(copy_b(l2)){{int64_t v7=copy_i(l0);int_check(c,overflow);drop_i(l0);drop_b(l2);drop_i(l3);drop_i(l4);drop_i(l5);drop_i(l6);return v7;}
}else{}
{int64_t v8=({ int64_t v9=copy_i(l0); int64_t v10=INT64_C(1); int64_t v11=dsub(&overflow,v9,v10); drop_i(v9); drop_i(v10); v11; });drop_i(l4); l4=v8;live4=true;}
{int64_t v12=({int64_t v13=copy_i(l4);int_check(c,overflow);fn0(c,depth+1,v13);});drop_i(l6); l6=v12;live6=true;}
{int64_t v14=({ int64_t v15=copy_i(l0); int64_t v16=INT64_C(2); int64_t v17=dsub(&overflow,v15,v16); drop_i(v15); drop_i(v16); v17; });drop_i(l5); l5=v14;live5=true;}
{int64_t v18=({ int64_t v20=copy_i(l6); int64_t v21=({int64_t v19=copy_i(l5);int_check(c,overflow);fn0(c,depth+1,v19);}); int64_t v22=dadd(&overflow,v20,v21); drop_i(v20); drop_i(v21); v22; });int_check(c,overflow);drop_i(l0);drop_b(l2);drop_i(l3);drop_i(l4);drop_i(l5);drop_i(l6);return v18;}

int_check(c,overflow);drop_i(l0);drop_b(l2);drop_i(l3);drop_i(l4);drop_i(l5);drop_i(l6);fault(c);return (int64_t){0};
}
static void fn1(Context*c,uint32_t depth){if(depth>1001)fault(c);
bool overflow=false;
bool bounded=true;
int64_t l0={0};
int64_t l1={0};
bool live0=false;
bool live1=false;
{int64_t v0=INT64_C(35);drop_i(l0); l0=v0;live0=true;}
{int64_t v1=({int64_t v2=copy_i(l0);int_check(c,overflow);fn0(c,depth+1,v2);});drop_i(l1); l1=v1;live1=true;}
({int64_t v3=copy_i(l1);int_check(c,overflow);float_check(c);uint64_t v4=ptl_aot_host(c->rt,0,(uint64_t[]){(uint64_t)(v3)}); check(c);drop_i(v3);(void)0;});
int_check(c,overflow);drop_i(l0);drop_i(l1);return;

int_check(c,overflow);drop_i(l0);drop_i(l1);return;
}
static int dispatch(void*rt,uint32_t id,const uint64_t *restrict args,uint64_t *restrict result,uint32_t depth){if(!rt){switch(id){case 0:return 0;
case 1:return 0;
default:return 2;}}Context context={.rt=rt,.depth=depth};Context*c=&context;if(setjmp(c->trap))return 1;switch(id){
case 0:{
int64_t ret=fn0(c,depth+1,(int64_t)(args[0]));
result[0]=(uint64_t)(ret);
float_check(c);return 0;}
case 1:{
fn1(c,depth+1);
float_check(c);return 0;}
default:return 2;}}
int main(void){return ptl_aot_run("fn fib(n)\012    if n < 2\012        return n\012    end\012    return fib(n - 1) + fib(n - 2)\012end\012print(fib(35))\012", 102, "/root/PotatoLang/bench/native/fib.ptl", dispatch, (const unsigned char*)"\000\000\000\000\000\000\000\000\001\000\000\000\005\000\000\000\160\162\151\156\164\001\000\000\000\000\000\000\000\000\000", 31, 1);}
