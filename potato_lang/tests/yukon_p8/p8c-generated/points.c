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
typedef struct R0 { int64_t f0;int64_t f1; } R0;
typedef struct R1 { int64_t f0;int64_t f1; } R1;
static inline int64_t copy_i(int64_t v){return v;}
static inline void drop_i(int64_t v){}
static inline bool eq_i(int64_t a,int64_t b){return a==b;}
static inline double copy_f(double v){return v;}
static inline void drop_f(double v){}
static inline bool eq_f(double a,double b){return a==b;}
static inline bool copy_b(bool v){return v;}
static inline void drop_b(bool v){}
static inline bool eq_b(bool a,bool b){return a==b;}
static inline R0 copy_r0(R0 v){v.f0=copy_i(v.f0);v.f1=copy_i(v.f1);return v;}
static inline void drop_r0(R0 v){drop_i(v.f0);drop_i(v.f1);}
static inline bool eq_r0(R0 a,R0 b){return eq_i(a.f0,b.f0)&&eq_i(a.f1,b.f1);}
static inline R1 copy_r1(R1 v){v.f0=copy_i(v.f0);v.f1=copy_i(v.f1);return v;}
static inline void drop_r1(R1 v){drop_i(v.f0);drop_i(v.f1);}
static inline bool eq_r1(R1 a,R1 b){return eq_i(a.f0,b.f0)&&eq_i(a.f1,b.f1);}
static int64_t fn0(Context*c,uint32_t depth,int64_t l0);
static int64_t fn0b(Context*c,uint32_t depth,int64_t l0);
static void fn1(Context*c,uint32_t depth);
static int64_t fn0(Context*c,uint32_t depth,int64_t l0){if(depth>1001)fault(c);
bool overflow=false;
bool bounded=(l0>=0&&l0<=INT64_C(1000000000));
int64_t l1={0};
int64_t l2={0};
R0 l3={0};
R1 l4={0};
int64_t l5={0};
int64_t l6={0};
int64_t l7={0};
int64_t l8={0};
int64_t l9={0};
bool live0=true;
bool live1=false;
bool live2=false;
bool live3=false;
bool live4=false;
bool live5=false;
bool live6=false;
bool live7=false;
bool live8=false;
bool live9=false;
{int64_t v0=INT64_C(0);drop_i(l1); l1=v0;live1=true;}
{int64_t v1=l0; l9=v1;live9=true;}
{int64_t lo2=INT64_C(0),hi2=copy_i(l9),step2=INT64_C(1);if(!step2)fault(c);if(hi2>0){int64_t last2=hi2-1;if((((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(0)*last2+(__int128)INT64_C(2))>=INT64_MIN&&((__int128)INT64_C(0)*last2+(__int128)INT64_C(2))<=INT64_MAX)&&(((__int128)INT64_C(2)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(2)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(2)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(2)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(2)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(2)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(2)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(2)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(2)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(2)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(3)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(3)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(3)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(3)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&((__int128)INT64_C(0)+(__int128)hi2*(((__int128)INT64_C(3)*last2+(__int128)INT64_C(0))<INT64_C(0)?((__int128)INT64_C(3)*last2+(__int128)INT64_C(0)):INT64_C(0))>=INT64_MIN)&&((__int128)INT64_C(0)+(__int128)hi2*(((__int128)INT64_C(3)*last2+(__int128)INT64_C(0))>INT64_C(0)?((__int128)INT64_C(3)*last2+(__int128)INT64_C(0)):INT64_C(0))<=INT64_MAX)){l1=(int64_t)((__int128)INT64_C(0)+(((__int128)INT64_C(3)*last2)*hi2/2+(__int128)INT64_C(0)*hi2)-((__int128)INT64_C(3)*last2+(__int128)INT64_C(0)));l2=last2;live2=true;{int64_t v3=l2; l5=v3;live5=true;}
{int64_t v4=({ int64_t v5=copy_i(l2); int64_t v6=INT64_C(2); int64_t v7=(bounded?(v5*v6):dmul(&overflow,v5,v6)); drop_i(v5); drop_i(v6); v7; });drop_i(l6); l6=v4;live6=true;}
{R0 v8=({int64_t v9=copy_i(l5);int64_t v10=copy_i(l6);(R0){v9,v10};});drop_r0(l3); l3=v8;live3=true;}
{int64_t v11=({ R0 v12=l3; int64_t v13=copy_i(v12.f0);  v13; });drop_i(l7); l7=v11;live7=true;}
{int64_t v14=({ R0 v15=l3; int64_t v16=copy_i(v15.f1);  v16; });drop_i(l8); l8=v14;live8=true;}
{R1 v17=({int64_t v18=copy_i(l7);int64_t v19=copy_i(l8);(R1){v18,v19};});drop_r1(l4); l4=v17;live4=true;}
{int64_t v20=({ int64_t v28=copy_i(l1); int64_t v29=({ int64_t v25=({ R1 v21=l4; int64_t v22=copy_i(v21.f0);  v22; }); int64_t v26=({ R1 v23=l4; int64_t v24=copy_i(v23.f1);  v24; }); int64_t v27=dadd(&overflow,v25,v26); drop_i(v25); drop_i(v26); v27; }); int64_t v30=dadd(&overflow,v28,v29); drop_i(v28); drop_i(v29); v30; }); drop_i(l1); l1=v20;}
live1=true;
}else{for(int64_t counter2=lo2;counter2<hi2;++counter2){l2=counter2;live2=true;{int64_t v3=l2; l5=v3;live5=true;}
{int64_t v4=({ int64_t v5=copy_i(l2); int64_t v6=INT64_C(2); int64_t v7=(bounded?(v5*v6):dmul(&overflow,v5,v6)); drop_i(v5); drop_i(v6); v7; });drop_i(l6); l6=v4;live6=true;}
{R0 v8=({int64_t v9=copy_i(l5);int64_t v10=copy_i(l6);(R0){v9,v10};});drop_r0(l3); l3=v8;live3=true;}
{int64_t v11=({ R0 v12=l3; int64_t v13=copy_i(v12.f0);  v13; });drop_i(l7); l7=v11;live7=true;}
{int64_t v14=({ R0 v15=l3; int64_t v16=copy_i(v15.f1);  v16; });drop_i(l8); l8=v14;live8=true;}
{R1 v17=({int64_t v18=copy_i(l7);int64_t v19=copy_i(l8);(R1){v18,v19};});drop_r1(l4); l4=v17;live4=true;}
{int64_t v20=({ int64_t v28=copy_i(l1); int64_t v29=({ int64_t v25=({ R1 v21=l4; int64_t v22=copy_i(v21.f0);  v22; }); int64_t v26=({ R1 v23=l4; int64_t v24=copy_i(v23.f1);  v24; }); int64_t v27=dadd(&overflow,v25,v26); drop_i(v25); drop_i(v26); v27; }); int64_t v30=dadd(&overflow,v28,v29); drop_i(v28); drop_i(v29); v30; }); drop_i(l1); l1=v20;}
live1=true;
}}}int_check(c,overflow);float_check(c);}
{int64_t v31=copy_i(l1);int_check(c,overflow);drop_i(l0);drop_i(l1);drop_i(l2);drop_r0(l3);drop_r1(l4);drop_i(l6);drop_i(l7);drop_i(l8);return v31;}

int_check(c,overflow);drop_i(l0);drop_i(l1);drop_i(l2);drop_r0(l3);drop_r1(l4);drop_i(l6);drop_i(l7);drop_i(l8);fault(c);return (int64_t){0};
}
static int64_t fn0b(Context*c,uint32_t depth,int64_t l0){if(depth>1001)fault(c);
bool overflow=false;
const bool bounded=true;
int64_t l1={0};
int64_t l2={0};
R0 l3={0};
R1 l4={0};
int64_t l5={0};
int64_t l6={0};
int64_t l7={0};
int64_t l8={0};
int64_t l9={0};
bool live0=true;
bool live1=false;
bool live2=false;
bool live3=false;
bool live4=false;
bool live5=false;
bool live6=false;
bool live7=false;
bool live8=false;
bool live9=false;
{int64_t v0=INT64_C(0);drop_i(l1); l1=v0;live1=true;}
{int64_t v1=l0; l9=v1;live9=true;}
{int64_t lo2=INT64_C(0),hi2=copy_i(l9),step2=INT64_C(1);if(!step2)fault(c);if(hi2>0){int64_t last2=hi2-1;if((((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(0)*last2+(__int128)INT64_C(2))>=INT64_MIN&&((__int128)INT64_C(0)*last2+(__int128)INT64_C(2))<=INT64_MAX)&&(((__int128)INT64_C(2)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(2)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(2)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(2)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(2)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(2)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(2)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(2)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(1)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(2)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(2)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(3)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(3)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&(((__int128)INT64_C(3)*last2+(__int128)INT64_C(0))>=INT64_MIN&&((__int128)INT64_C(3)*last2+(__int128)INT64_C(0))<=INT64_MAX)&&((__int128)INT64_C(0)+(__int128)hi2*(((__int128)INT64_C(3)*last2+(__int128)INT64_C(0))<INT64_C(0)?((__int128)INT64_C(3)*last2+(__int128)INT64_C(0)):INT64_C(0))>=INT64_MIN)&&((__int128)INT64_C(0)+(__int128)hi2*(((__int128)INT64_C(3)*last2+(__int128)INT64_C(0))>INT64_C(0)?((__int128)INT64_C(3)*last2+(__int128)INT64_C(0)):INT64_C(0))<=INT64_MAX)){l1=(int64_t)((__int128)INT64_C(0)+(((__int128)INT64_C(3)*last2)*hi2/2+(__int128)INT64_C(0)*hi2)-((__int128)INT64_C(3)*last2+(__int128)INT64_C(0)));l2=last2;live2=true;{int64_t v3=l2; l5=v3;live5=true;}
{int64_t v4=({ int64_t v5=copy_i(l2); int64_t v6=INT64_C(2); int64_t v7=(bounded?(v5*v6):dmul(&overflow,v5,v6)); drop_i(v5); drop_i(v6); v7; });drop_i(l6); l6=v4;live6=true;}
{R0 v8=({int64_t v9=copy_i(l5);int64_t v10=copy_i(l6);(R0){v9,v10};});drop_r0(l3); l3=v8;live3=true;}
{int64_t v11=({ R0 v12=l3; int64_t v13=copy_i(v12.f0);  v13; });drop_i(l7); l7=v11;live7=true;}
{int64_t v14=({ R0 v15=l3; int64_t v16=copy_i(v15.f1);  v16; });drop_i(l8); l8=v14;live8=true;}
{R1 v17=({int64_t v18=copy_i(l7);int64_t v19=copy_i(l8);(R1){v18,v19};});drop_r1(l4); l4=v17;live4=true;}
{int64_t v20=({ int64_t v28=copy_i(l1); int64_t v29=({ int64_t v25=({ R1 v21=l4; int64_t v22=copy_i(v21.f0);  v22; }); int64_t v26=({ R1 v23=l4; int64_t v24=copy_i(v23.f1);  v24; }); int64_t v27=dadd(&overflow,v25,v26); drop_i(v25); drop_i(v26); v27; }); int64_t v30=dadd(&overflow,v28,v29); drop_i(v28); drop_i(v29); v30; }); drop_i(l1); l1=v20;}
live1=true;
}else{for(int64_t counter2=lo2;counter2<hi2;++counter2){l2=counter2;live2=true;{int64_t v3=l2; l5=v3;live5=true;}
{int64_t v4=({ int64_t v5=copy_i(l2); int64_t v6=INT64_C(2); int64_t v7=(bounded?(v5*v6):dmul(&overflow,v5,v6)); drop_i(v5); drop_i(v6); v7; });drop_i(l6); l6=v4;live6=true;}
{R0 v8=({int64_t v9=copy_i(l5);int64_t v10=copy_i(l6);(R0){v9,v10};});drop_r0(l3); l3=v8;live3=true;}
{int64_t v11=({ R0 v12=l3; int64_t v13=copy_i(v12.f0);  v13; });drop_i(l7); l7=v11;live7=true;}
{int64_t v14=({ R0 v15=l3; int64_t v16=copy_i(v15.f1);  v16; });drop_i(l8); l8=v14;live8=true;}
{R1 v17=({int64_t v18=copy_i(l7);int64_t v19=copy_i(l8);(R1){v18,v19};});drop_r1(l4); l4=v17;live4=true;}
{int64_t v20=({ int64_t v28=copy_i(l1); int64_t v29=({ int64_t v25=({ R1 v21=l4; int64_t v22=copy_i(v21.f0);  v22; }); int64_t v26=({ R1 v23=l4; int64_t v24=copy_i(v23.f1);  v24; }); int64_t v27=dadd(&overflow,v25,v26); drop_i(v25); drop_i(v26); v27; }); int64_t v30=dadd(&overflow,v28,v29); drop_i(v28); drop_i(v29); v30; }); drop_i(l1); l1=v20;}
live1=true;
}}}int_check(c,overflow);float_check(c);}
{int64_t v31=copy_i(l1);int_check(c,overflow);drop_i(l0);drop_i(l1);drop_i(l2);drop_r0(l3);drop_r1(l4);drop_i(l6);drop_i(l7);drop_i(l8);return v31;}

int_check(c,overflow);drop_i(l0);drop_i(l1);drop_i(l2);drop_r0(l3);drop_r1(l4);drop_i(l6);drop_i(l7);drop_i(l8);fault(c);return (int64_t){0};
}
static void fn1(Context*c,uint32_t depth){if(depth>1001)fault(c);
bool overflow=false;
bool bounded=true;
int64_t l0={0};
int64_t l1={0};
bool live0=false;
bool live1=false;
{int64_t v0=INT64_C(10000000);drop_i(l0); l0=v0;live0=true;}
{int64_t v1=({int64_t v2=copy_i(l0);(bounded?fn0b(c,depth+1,v2):fn0(c,depth+1,v2));});drop_i(l1); l1=v1;live1=true;}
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
int main(void){return ptl_aot_run("type Point(x: int, y: int)\012fn points(n: int) -> int\012    var total = 0\012    for i in range(n)\012        let p = Point(i, i * 2)\012        let pair = (p.x, p.y)\012        total += pair[0] + pair[1]\012    end\012    return total\012end\012print(points(10000000))\012", 242, "/root/PotatoLang/bench/native/points.ptl", dispatch, (const unsigned char*)"\000\000\000\000\002\000\000\000\005\000\000\000\120\157\151\156\164\002\000\000\000\001\000\000\000\170\000\000\000\000\000\001\000\000\000\171\000\000\000\000\000\007\000\000\000\044\164\165\160\154\145\060\002\000\000\000\001\000\000\000\060\000\000\000\000\000\001\000\000\000\061\000\000\000\000\000\001\000\000\000\005\000\000\000\160\162\151\156\164\001\000\000\000\000\000\000\000\000\000", 99, 1);}
