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
static inline void* copy_h(void* v){ptl_aot_handle_retain(v);return v;}
static inline void drop_h(void* v){if(v)ptl_aot_handle_drop(v);}
static inline bool eq_h(void* a,void* b){return a==b;}
static inline List* copy_l0(List* v){if(v)v->rc++;return v;}
static inline void drop_l0(List* v){if(v){if(v->rc>1)--v->rc;else ptl_aot_list_drop(v);}}
static inline bool eq_l0(List* a,List* b){return ({bool same=a->len==b->len;if(same){double *restrict x=(double*)(a+1);double *restrict y=(double*)(b+1);for(int64_t j=0;j<a->len;j++)if(!eq_f(x[j],y[j])){same=false;break;}}same;});}
static double fn0(Context*c,uint32_t depth,int64_t l0,int64_t l1);
static double fn0b(Context*c,uint32_t depth,int64_t l0,int64_t l1);
static List* fn1(Context*c,uint32_t depth,List* l0,bool l1);
static List* fn1b(Context*c,uint32_t depth,List* l0,bool l1);
static double fn2(Context*c,uint32_t depth,int64_t l0);
static double fn2b(Context*c,uint32_t depth,int64_t l0);
static void fn3(Context*c,uint32_t depth);
static double fn0(Context*c,uint32_t depth,int64_t l0,int64_t l1){if(depth>1001)fault(c);
bool overflow=false;
bool float_overflow=false;
bool bounded=(l0>=0&&l0<=INT64_C(1000000000))&&(l1>=0&&l1<=INT64_C(1000000000));
int64_t l2={0};
bool live0=true;
bool live1=true;
bool live2=false;
{int64_t v0=({ int64_t v1=copy_i(l0); int64_t v2=copy_i(l1); int64_t v3=(bounded?(v1+v2):dadd(&overflow,v1,v2)); drop_i(v1); drop_i(v2); v3; });drop_i(l2); l2=v0;live2=true;}
{double v4=({ double v21=1.00000000000000000e0; double v22=({ int64_t v20=({ int64_t v17=({ int64_t v14=({ int64_t v11=({ int64_t v8=copy_i(l2); int64_t v9=({ int64_t v5=copy_i(l2); int64_t v6=INT64_C(1); int64_t v7=(bounded?(v5+v6):dadd(&overflow,v5,v6)); drop_i(v5); drop_i(v6); v7; }); int64_t v10=(bounded?(v8*v9):dmul(&overflow,v8,v9)); drop_i(v8); drop_i(v9); v10; }); int64_t v12=INT64_C(2); int64_t v13=(bounded?(v11/v12):idiv(c,v11,v12)); drop_i(v11); drop_i(v12); v13; }); int64_t v15=copy_i(l0); int64_t v16=(bounded?(v14+v15):dadd(&overflow,v14,v15)); drop_i(v14); drop_i(v15); v16; }); int64_t v18=INT64_C(1); int64_t v19=(bounded?(v17+v18):dadd(&overflow,v17,v18)); drop_i(v17); drop_i(v18); v19; }); (double)v20; }); double v23=v21/v22; drop_f(v21); drop_f(v22); v23; });int_check(c,overflow);if(__builtin_expect(float_overflow,0))fault(c);drop_i(l0);drop_i(l1);drop_i(l2);return v4;}

int_check(c,overflow);if(__builtin_expect(float_overflow,0))fault(c);drop_i(l0);drop_i(l1);drop_i(l2);fault(c);return (double){0};
}
static double fn0b(Context*c,uint32_t depth,int64_t l0,int64_t l1){if(depth>1001)fault(c);
bool overflow=false;
bool float_overflow=false;
const bool bounded=true;
int64_t l2={0};
bool live0=true;
bool live1=true;
bool live2=false;
{int64_t v0=({ int64_t v1=copy_i(l0); int64_t v2=copy_i(l1); int64_t v3=(bounded?(v1+v2):dadd(&overflow,v1,v2)); drop_i(v1); drop_i(v2); v3; });drop_i(l2); l2=v0;live2=true;}
{double v4=({ double v21=1.00000000000000000e0; double v22=({ int64_t v20=({ int64_t v17=({ int64_t v14=({ int64_t v11=({ int64_t v8=copy_i(l2); int64_t v9=({ int64_t v5=copy_i(l2); int64_t v6=INT64_C(1); int64_t v7=(bounded?(v5+v6):dadd(&overflow,v5,v6)); drop_i(v5); drop_i(v6); v7; }); int64_t v10=(bounded?(v8*v9):dmul(&overflow,v8,v9)); drop_i(v8); drop_i(v9); v10; }); int64_t v12=INT64_C(2); int64_t v13=(bounded?(v11/v12):idiv(c,v11,v12)); drop_i(v11); drop_i(v12); v13; }); int64_t v15=copy_i(l0); int64_t v16=(bounded?(v14+v15):dadd(&overflow,v14,v15)); drop_i(v14); drop_i(v15); v16; }); int64_t v18=INT64_C(1); int64_t v19=(bounded?(v17+v18):dadd(&overflow,v17,v18)); drop_i(v17); drop_i(v18); v19; }); (double)v20; }); double v23=v21/v22; drop_f(v21); drop_f(v22); v23; });int_check(c,overflow);if(__builtin_expect(float_overflow,0))fault(c);drop_i(l0);drop_i(l1);drop_i(l2);return v4;}

int_check(c,overflow);if(__builtin_expect(float_overflow,0))fault(c);drop_i(l0);drop_i(l1);drop_i(l2);fault(c);return (double){0};
}
static List* fn1(Context*c,uint32_t depth,List* l0,bool l1){if(depth>1001)fault(c);
bool overflow=false;
bool float_overflow=false;
bool bounded=(l0->len<=INT64_C(1000000000));
List* l2={0};
int64_t l3={0};
double l4={0};
int64_t l5={0};
double l6={0};
List* l7={0};
int64_t l8={0};
int64_t l9={0};
double l10={0};
int64_t l11={0};
int64_t l12={0};
double l13={0};
List* l14={0};
int64_t l15={0};
double l16={0};
int64_t l17={0};
List* l18={0};
int64_t l19={0};
bool live0=true;
bool live1=true;
bool live2=false;
bool live3=false;
bool live4=false;
bool live5=false;
bool live6=false;
bool live7=false;
bool live8=false;
bool live9=false;
bool live10=false;
bool live11=false;
bool live12=false;
bool live13=false;
bool live14=false;
bool live15=false;
bool live16=false;
bool live17=false;
bool live18=false;
bool live19=false;
{double v0=0.00000000000000000e0;drop_f(l6); l6=v0;live6=true;}
{List* v1=l0; l7=v1;live7=true;}
{List* v2=({double v3=copy_f(l6);int64_t v4=({List *v6=l7;int64_t n=v6->len; n;});int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);List *v5=new_list(c,0, v4);for(int64_t j=0;j<v5->len;j++)((double*)(v5+1))[j]=copy_f(v3);drop_f(v3);v5;});drop_l0(l2); l2=v2;live2=true;}
{List* v7=l0; l18=v7;live18=true;}
{int64_t v8=({List *v9=l18;int64_t n=v9->len; n;});drop_i(l19); l19=v8;live19=true;}
{int64_t lo10=INT64_C(0),hi10=copy_i(l19),step10=INT64_C(1);if(!step10)fault(c);for(int64_t counter10=lo10;counter10<hi10;++counter10){l3=counter10;live3=true;{double v11=0.00000000000000000e0;drop_f(l4); l4=v11;live4=true;}
{List* v12=l0; l14=v12;live14=true;}
{int64_t v13=({List *v14=l14;int64_t n=v14->len; n;});drop_i(l15); l15=v13;live15=true;}
{int64_t lo15=INT64_C(0),hi15=copy_i(l15),step15=INT64_C(1);if(!step15)fault(c);for(int64_t counter15=lo15;counter15<hi15;++counter15){l5=counter15;live5=true;if(copy_b(l1)){{double v16=({double v17=l4;dfinite(&float_overflow,v17,v17,v17);v17;});drop_f(l10); l10=v16;live10=true;}
{int64_t v18=l5; l8=v18;live8=true;}
{int64_t v19=l3; l9=v19;live9=true;}
{double v20=({ double v29=copy_f(l10); double v30=({ double v26=({int64_t v21=copy_i(l8);int64_t v22=copy_i(l9);(bounded?fn0b(c,depth+1,v21,v22):fn0(c,depth+1,v21,v22));}); double v27=({List *v23=l0;int64_t v24=copy_i(l5);double *restrict data=(double*)(v23+1);double v25=copy_f(data[v24]); v25;}); double v28=v26*v27; drop_f(v26); drop_f(v27); v28; }); double v31=v29+v30; drop_f(v29); drop_f(v30); v31; }); drop_f(l4); l4=v20;}
live4=true;
}else{{double v32=({double v33=l4;dfinite(&float_overflow,v33,v33,v33);v33;});drop_f(l13); l13=v32;live13=true;}
{int64_t v34=l3; l11=v34;live11=true;}
{int64_t v35=l5; l12=v35;live12=true;}
{double v36=({ double v45=copy_f(l13); double v46=({ double v42=({int64_t v37=copy_i(l11);int64_t v38=copy_i(l12);(bounded?fn0b(c,depth+1,v37,v38):fn0(c,depth+1,v37,v38));}); double v43=({List *v39=l0;int64_t v40=copy_i(l5);double *restrict data=(double*)(v39+1);double v41=copy_f(data[v40]); v41;}); double v44=v42*v43; drop_f(v42); drop_f(v43); v44; }); double v47=v45+v46; drop_f(v45); drop_f(v46); v47; }); drop_f(l4); l4=v36;}
live4=true;
}
}dfinite(&float_overflow,l4,l4,l4);}
{double v48=l4; l16=v48;live16=true;}
{int64_t v49=l3; l17=v49;live17=true;}
{double v50=({double v51=l16;dfinite(&float_overflow,v51,v51,v51);v51;});int64_t v52=index_at(c,copy_i(l17),(l2)->len);if((l2)->rc!=1){int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);}l2=unique(c,l2,false); drop_f(((double*)(l2+1))[v52]); ((double*)(l2+1))[v52]=v50;}
if(__builtin_expect(overflow|float_overflow,0))fault(c);}int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);}
{List* v53=copy_l0(l2);int_check(c,overflow);if(__builtin_expect(float_overflow,0))fault(c);drop_b(l1);drop_l0(l2);drop_i(l3);drop_f(l4);drop_i(l5);drop_f(l6);drop_f(l10);drop_f(l13);drop_i(l15);drop_i(l19);return v53;}

int_check(c,overflow);if(__builtin_expect(float_overflow,0))fault(c);drop_b(l1);drop_l0(l2);drop_i(l3);drop_f(l4);drop_i(l5);drop_f(l6);drop_f(l10);drop_f(l13);drop_i(l15);drop_i(l19);fault(c);return (List*){0};
}
static List* fn1b(Context*c,uint32_t depth,List* l0,bool l1){if(depth>1001)fault(c);
bool overflow=false;
bool float_overflow=false;
const bool bounded=true;
List* l2={0};
int64_t l3={0};
double l4={0};
int64_t l5={0};
double l6={0};
List* l7={0};
int64_t l8={0};
int64_t l9={0};
double l10={0};
int64_t l11={0};
int64_t l12={0};
double l13={0};
List* l14={0};
int64_t l15={0};
double l16={0};
int64_t l17={0};
List* l18={0};
int64_t l19={0};
bool live0=true;
bool live1=true;
bool live2=false;
bool live3=false;
bool live4=false;
bool live5=false;
bool live6=false;
bool live7=false;
bool live8=false;
bool live9=false;
bool live10=false;
bool live11=false;
bool live12=false;
bool live13=false;
bool live14=false;
bool live15=false;
bool live16=false;
bool live17=false;
bool live18=false;
bool live19=false;
{double v0=0.00000000000000000e0;drop_f(l6); l6=v0;live6=true;}
{List* v1=l0; l7=v1;live7=true;}
{List* v2=({double v3=copy_f(l6);int64_t v4=({List *v6=l7;int64_t n=v6->len; n;});int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);List *v5=new_list(c,0, v4);for(int64_t j=0;j<v5->len;j++)((double*)(v5+1))[j]=copy_f(v3);drop_f(v3);v5;});drop_l0(l2); l2=v2;live2=true;}
{List* v7=l0; l18=v7;live18=true;}
{int64_t v8=({List *v9=l18;int64_t n=v9->len; n;});drop_i(l19); l19=v8;live19=true;}
{int64_t lo10=INT64_C(0),hi10=copy_i(l19),step10=INT64_C(1);if(!step10)fault(c);for(int64_t counter10=lo10;counter10<hi10;++counter10){l3=counter10;live3=true;{double v11=0.00000000000000000e0;drop_f(l4); l4=v11;live4=true;}
{List* v12=l0; l14=v12;live14=true;}
{int64_t v13=({List *v14=l14;int64_t n=v14->len; n;});drop_i(l15); l15=v13;live15=true;}
{int64_t lo15=INT64_C(0),hi15=copy_i(l15),step15=INT64_C(1);if(!step15)fault(c);for(int64_t counter15=lo15;counter15<hi15;++counter15){l5=counter15;live5=true;if(copy_b(l1)){{double v16=({double v17=l4;dfinite(&float_overflow,v17,v17,v17);v17;});drop_f(l10); l10=v16;live10=true;}
{int64_t v18=l5; l8=v18;live8=true;}
{int64_t v19=l3; l9=v19;live9=true;}
{double v20=({ double v29=copy_f(l10); double v30=({ double v26=({int64_t v21=copy_i(l8);int64_t v22=copy_i(l9);(bounded?fn0b(c,depth+1,v21,v22):fn0(c,depth+1,v21,v22));}); double v27=({List *v23=l0;int64_t v24=copy_i(l5);double *restrict data=(double*)(v23+1);double v25=copy_f(data[v24]); v25;}); double v28=v26*v27; drop_f(v26); drop_f(v27); v28; }); double v31=v29+v30; drop_f(v29); drop_f(v30); v31; }); drop_f(l4); l4=v20;}
live4=true;
}else{{double v32=({double v33=l4;dfinite(&float_overflow,v33,v33,v33);v33;});drop_f(l13); l13=v32;live13=true;}
{int64_t v34=l3; l11=v34;live11=true;}
{int64_t v35=l5; l12=v35;live12=true;}
{double v36=({ double v45=copy_f(l13); double v46=({ double v42=({int64_t v37=copy_i(l11);int64_t v38=copy_i(l12);(bounded?fn0b(c,depth+1,v37,v38):fn0(c,depth+1,v37,v38));}); double v43=({List *v39=l0;int64_t v40=copy_i(l5);double *restrict data=(double*)(v39+1);double v41=copy_f(data[v40]); v41;}); double v44=v42*v43; drop_f(v42); drop_f(v43); v44; }); double v47=v45+v46; drop_f(v45); drop_f(v46); v47; }); drop_f(l4); l4=v36;}
live4=true;
}
}dfinite(&float_overflow,l4,l4,l4);}
{double v48=l4; l16=v48;live16=true;}
{int64_t v49=l3; l17=v49;live17=true;}
{double v50=({double v51=l16;dfinite(&float_overflow,v51,v51,v51);v51;});int64_t v52=index_at(c,copy_i(l17),(l2)->len);if((l2)->rc!=1){int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);}l2=unique(c,l2,false); drop_f(((double*)(l2+1))[v52]); ((double*)(l2+1))[v52]=v50;}
if(__builtin_expect(overflow|float_overflow,0))fault(c);}int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);}
{List* v53=copy_l0(l2);int_check(c,overflow);if(__builtin_expect(float_overflow,0))fault(c);drop_b(l1);drop_l0(l2);drop_i(l3);drop_f(l4);drop_i(l5);drop_f(l6);drop_f(l10);drop_f(l13);drop_i(l15);drop_i(l19);return v53;}

int_check(c,overflow);if(__builtin_expect(float_overflow,0))fault(c);drop_b(l1);drop_l0(l2);drop_i(l3);drop_f(l4);drop_i(l5);drop_f(l6);drop_f(l10);drop_f(l13);drop_i(l15);drop_i(l19);fault(c);return (List*){0};
}
static double fn2(Context*c,uint32_t depth,int64_t l0){if(depth>1001)fault(c);
bool overflow=false;
bool float_overflow=false;
bool bounded=(l0>=0&&l0<=INT64_C(1000000000));
List* l1={0};
List* l2={0};
int64_t l3={0};
double l4={0};
double l5={0};
int64_t l6={0};
double l7={0};
double l8={0};
List* l9={0};
bool l10={0};
List* l11={0};
bool l12={0};
List* l13={0};
List* l14={0};
bool l15={0};
List* l16={0};
bool l17={0};
List* l18={0};
int64_t l19={0};
int64_t l20={0};
double l21={0};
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
bool live10=false;
bool live11=false;
bool live12=false;
bool live13=false;
bool live14=false;
bool live15=false;
bool live16=false;
bool live17=false;
bool live18=false;
bool live19=false;
bool live20=false;
bool live21=false;
{double v0=1.00000000000000000e0;drop_f(l7); l7=v0;live7=true;}
{List* v1=({double v2=copy_f(l7);int64_t v3=copy_i(l0);int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);List *v4=new_list(c,0, v3);for(int64_t j=0;j<v4->len;j++)((double*)(v4+1))[j]=copy_f(v2);drop_f(v2);v4;});drop_l0(l1); l1=v1;live1=true;}
{double v5=0.00000000000000000e0;drop_f(l8); l8=v5;live8=true;}
{List* v6=({double v7=copy_f(l8);int64_t v8=copy_i(l0);int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);List *v9=new_list(c,0, v8);for(int64_t j=0;j<v9->len;j++)((double*)(v9+1))[j]=copy_f(v7);drop_f(v7);v9;});drop_l0(l2); l2=v6;live2=true;}
{int64_t v10=INT64_C(10);drop_i(l19); l19=v10;live19=true;}
{int64_t lo11=INT64_C(0),hi11=copy_i(l19),step11=INT64_C(1);if(!step11)fault(c);_Pragma("GCC unroll 10") for(int64_t counter11=lo11;counter11<hi11;++counter11){l3=counter11;live3=true;{List* v12=l1; l9=v12;live9=true;}
{bool v13=false;drop_b(l10); l10=v13;live10=true;}
{List* v14=({List* v15=l9;bool v16=copy_b(l10);fn1(c,depth+1,v15,v16);});drop_l0(l11); l11=v14;live11=true;}
{bool v17=true;drop_b(l12); l12=v17;live12=true;}
{List* v18=({List* v19=l11;bool v20=copy_b(l12);fn1(c,depth+1,v19,v20);});drop_l0(l13); l13=v18;live13=true;}
drop_l0(l11); l11=(List*){0};
{List* v21=({List* v22=l13;l13=(List*){0};v22;}); drop_l0(l2); l2=v21;}
live2=true;
drop_l0(l13); l13=(List*){0};
{List* v23=l2; l14=v23;live14=true;}
{bool v24=false;drop_b(l15); l15=v24;live15=true;}
{List* v25=({List* v26=l14;bool v27=copy_b(l15);fn1(c,depth+1,v26,v27);});drop_l0(l16); l16=v25;live16=true;}
{bool v28=true;drop_b(l17); l17=v28;live17=true;}
{List* v29=({List* v30=l16;bool v31=copy_b(l17);fn1(c,depth+1,v30,v31);});drop_l0(l18); l18=v29;live18=true;}
drop_l0(l16); l16=(List*){0};
{List* v32=({List* v33=l18;l18=(List*){0};v33;}); drop_l0(l1); l1=v32;}
live1=true;
drop_l0(l18); l18=(List*){0};
}int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);}
{double v34=0.00000000000000000e0;drop_f(l4); l4=v34;live4=true;}
{double v35=0.00000000000000000e0;drop_f(l5); l5=v35;live5=true;}
{int64_t v36=l0; l20=v36;live20=true;}
{int64_t lo37=INT64_C(0),hi37=copy_i(l20),step37=INT64_C(1);if(!step37)fault(c);for(int64_t counter37=lo37;counter37<hi37;++counter37){l6=counter37;live6=true;{double v38=({ double v48=copy_f(l4); double v49=({ double v45=({List *v39=l1;int64_t v40=copy_i(l6);double *restrict data=(double*)(v39+1);double v41=copy_f(data[(bounded?index_positive(c,v40,v39->len):index_at(c,v40,v39->len))]); v41;}); double v46=({List *v42=l2;int64_t v43=copy_i(l6);double *restrict data=(double*)(v42+1);double v44=copy_f(data[(bounded?index_positive(c,v43,v42->len):index_at(c,v43,v42->len))]); v44;}); double v47=v45*v46; drop_f(v45); drop_f(v46); v47; }); double v50=v48+v49; drop_f(v48); drop_f(v49); v50; }); drop_f(l4); l4=v38;}
live4=true;
{double v51=({ double v61=copy_f(l5); double v62=({ double v58=({List *v52=l2;int64_t v53=copy_i(l6);double *restrict data=(double*)(v52+1);double v54=copy_f(data[(bounded?index_positive(c,v53,v52->len):index_at(c,v53,v52->len))]); v54;}); double v59=({List *v55=l2;int64_t v56=copy_i(l6);double *restrict data=(double*)(v55+1);double v57=copy_f(data[(bounded?index_positive(c,v56,v55->len):index_at(c,v56,v55->len))]); v57;}); double v60=v58*v59; drop_f(v58); drop_f(v59); v60; }); double v63=v61+v62; drop_f(v61); drop_f(v62); v63; }); drop_f(l5); l5=v51;}
live5=true;
}dfinite(&float_overflow,l4,l4,l4);dfinite(&float_overflow,l5,l5,l5);int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);}
{double v64=({ double v65=copy_f(l4); double v66=copy_f(l5); double v67=v65/v66; drop_f(v65); drop_f(v66); v67; });drop_f(l21); l21=v64;live21=true;}
{double v68=({ double v69=copy_f(l21); sqrt(v69); });int_check(c,overflow);if(__builtin_expect(float_overflow,0))fault(c);drop_i(l0);drop_l0(l1);drop_l0(l2);drop_i(l3);drop_f(l4);drop_f(l5);drop_i(l6);drop_f(l7);drop_f(l8);drop_b(l10);drop_l0(l11);drop_b(l12);drop_l0(l13);drop_b(l15);drop_l0(l16);drop_b(l17);drop_l0(l18);drop_i(l19);drop_f(l21);return v68;}

int_check(c,overflow);if(__builtin_expect(float_overflow,0))fault(c);drop_i(l0);drop_l0(l1);drop_l0(l2);drop_i(l3);drop_f(l4);drop_f(l5);drop_i(l6);drop_f(l7);drop_f(l8);drop_b(l10);drop_l0(l11);drop_b(l12);drop_l0(l13);drop_b(l15);drop_l0(l16);drop_b(l17);drop_l0(l18);drop_i(l19);drop_f(l21);fault(c);return (double){0};
}
static double fn2b(Context*c,uint32_t depth,int64_t l0){if(depth>1001)fault(c);
bool overflow=false;
bool float_overflow=false;
const bool bounded=true;
List* l1={0};
List* l2={0};
int64_t l3={0};
double l4={0};
double l5={0};
int64_t l6={0};
double l7={0};
double l8={0};
List* l9={0};
bool l10={0};
List* l11={0};
bool l12={0};
List* l13={0};
List* l14={0};
bool l15={0};
List* l16={0};
bool l17={0};
List* l18={0};
int64_t l19={0};
int64_t l20={0};
double l21={0};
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
bool live10=false;
bool live11=false;
bool live12=false;
bool live13=false;
bool live14=false;
bool live15=false;
bool live16=false;
bool live17=false;
bool live18=false;
bool live19=false;
bool live20=false;
bool live21=false;
{double v0=1.00000000000000000e0;drop_f(l7); l7=v0;live7=true;}
{List* v1=({double v2=copy_f(l7);int64_t v3=copy_i(l0);int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);List *v4=new_list(c,0, v3);for(int64_t j=0;j<v4->len;j++)((double*)(v4+1))[j]=copy_f(v2);drop_f(v2);v4;});drop_l0(l1); l1=v1;live1=true;}
{double v5=0.00000000000000000e0;drop_f(l8); l8=v5;live8=true;}
{List* v6=({double v7=copy_f(l8);int64_t v8=copy_i(l0);int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);List *v9=new_list(c,0, v8);for(int64_t j=0;j<v9->len;j++)((double*)(v9+1))[j]=copy_f(v7);drop_f(v7);v9;});drop_l0(l2); l2=v6;live2=true;}
{int64_t v10=INT64_C(10);drop_i(l19); l19=v10;live19=true;}
{int64_t lo11=INT64_C(0),hi11=copy_i(l19),step11=INT64_C(1);if(!step11)fault(c);_Pragma("GCC unroll 10") for(int64_t counter11=lo11;counter11<hi11;++counter11){l3=counter11;live3=true;{List* v12=l1; l9=v12;live9=true;}
{bool v13=false;drop_b(l10); l10=v13;live10=true;}
{List* v14=({List* v15=l9;bool v16=copy_b(l10);fn1(c,depth+1,v15,v16);});drop_l0(l11); l11=v14;live11=true;}
{bool v17=true;drop_b(l12); l12=v17;live12=true;}
{List* v18=({List* v19=l11;bool v20=copy_b(l12);fn1(c,depth+1,v19,v20);});drop_l0(l13); l13=v18;live13=true;}
drop_l0(l11); l11=(List*){0};
{List* v21=({List* v22=l13;l13=(List*){0};v22;}); drop_l0(l2); l2=v21;}
live2=true;
drop_l0(l13); l13=(List*){0};
{List* v23=l2; l14=v23;live14=true;}
{bool v24=false;drop_b(l15); l15=v24;live15=true;}
{List* v25=({List* v26=l14;bool v27=copy_b(l15);fn1(c,depth+1,v26,v27);});drop_l0(l16); l16=v25;live16=true;}
{bool v28=true;drop_b(l17); l17=v28;live17=true;}
{List* v29=({List* v30=l16;bool v31=copy_b(l17);fn1(c,depth+1,v30,v31);});drop_l0(l18); l18=v29;live18=true;}
drop_l0(l16); l16=(List*){0};
{List* v32=({List* v33=l18;l18=(List*){0};v33;}); drop_l0(l1); l1=v32;}
live1=true;
drop_l0(l18); l18=(List*){0};
}int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);}
{double v34=0.00000000000000000e0;drop_f(l4); l4=v34;live4=true;}
{double v35=0.00000000000000000e0;drop_f(l5); l5=v35;live5=true;}
{int64_t v36=l0; l20=v36;live20=true;}
{int64_t lo37=INT64_C(0),hi37=copy_i(l20),step37=INT64_C(1);if(!step37)fault(c);for(int64_t counter37=lo37;counter37<hi37;++counter37){l6=counter37;live6=true;{double v38=({ double v48=copy_f(l4); double v49=({ double v45=({List *v39=l1;int64_t v40=copy_i(l6);double *restrict data=(double*)(v39+1);double v41=copy_f(data[(bounded?index_positive(c,v40,v39->len):index_at(c,v40,v39->len))]); v41;}); double v46=({List *v42=l2;int64_t v43=copy_i(l6);double *restrict data=(double*)(v42+1);double v44=copy_f(data[(bounded?index_positive(c,v43,v42->len):index_at(c,v43,v42->len))]); v44;}); double v47=v45*v46; drop_f(v45); drop_f(v46); v47; }); double v50=v48+v49; drop_f(v48); drop_f(v49); v50; }); drop_f(l4); l4=v38;}
live4=true;
{double v51=({ double v61=copy_f(l5); double v62=({ double v58=({List *v52=l2;int64_t v53=copy_i(l6);double *restrict data=(double*)(v52+1);double v54=copy_f(data[(bounded?index_positive(c,v53,v52->len):index_at(c,v53,v52->len))]); v54;}); double v59=({List *v55=l2;int64_t v56=copy_i(l6);double *restrict data=(double*)(v55+1);double v57=copy_f(data[(bounded?index_positive(c,v56,v55->len):index_at(c,v56,v55->len))]); v57;}); double v60=v58*v59; drop_f(v58); drop_f(v59); v60; }); double v63=v61+v62; drop_f(v61); drop_f(v62); v63; }); drop_f(l5); l5=v51;}
live5=true;
}dfinite(&float_overflow,l4,l4,l4);dfinite(&float_overflow,l5,l5,l5);int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);}
{double v64=({ double v65=copy_f(l4); double v66=copy_f(l5); double v67=v65/v66; drop_f(v65); drop_f(v66); v67; });drop_f(l21); l21=v64;live21=true;}
{double v68=({ double v69=copy_f(l21); sqrt(v69); });int_check(c,overflow);if(__builtin_expect(float_overflow,0))fault(c);drop_i(l0);drop_l0(l1);drop_l0(l2);drop_i(l3);drop_f(l4);drop_f(l5);drop_i(l6);drop_f(l7);drop_f(l8);drop_b(l10);drop_l0(l11);drop_b(l12);drop_l0(l13);drop_b(l15);drop_l0(l16);drop_b(l17);drop_l0(l18);drop_i(l19);drop_f(l21);return v68;}

int_check(c,overflow);if(__builtin_expect(float_overflow,0))fault(c);drop_i(l0);drop_l0(l1);drop_l0(l2);drop_i(l3);drop_f(l4);drop_f(l5);drop_i(l6);drop_f(l7);drop_f(l8);drop_b(l10);drop_l0(l11);drop_b(l12);drop_l0(l13);drop_b(l15);drop_l0(l16);drop_b(l17);drop_l0(l18);drop_i(l19);drop_f(l21);fault(c);return (double){0};
}
static void fn3(Context*c,uint32_t depth){if(depth>1001)fault(c);
bool overflow=false;
bool float_overflow=false;
bool bounded=true;
int64_t l0={0};
double l1={0};
void* l2={0};
void* l3={0};
bool live0=false;
bool live1=false;
bool live2=false;
bool live3=false;
{int64_t v0=INT64_C(300);drop_i(l0); l0=v0;live0=true;}
{double v1=({int64_t v2=copy_i(l0);({double rc=(bounded?fn2b(c,depth+1,v2):fn2(c,depth+1,v2));dfinite(&float_overflow,rc,rc,rc);rc;});});drop_f(l1); l1=v1;live1=true;}
{void* v3=({void* v4=ptl_aot_string("",0);void* v5=({double v6=copy_f(l1);void* v7=ptl_aot_string(".9f",3);int64_t v8=INT64_C(0);int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);uint64_t v9=ptl_aot_host(c->rt,0,(uint64_t[]){bits(v6),(uint64_t)(uintptr_t)(v7),(uint64_t)(v8)}); check(c);drop_f(v6);drop_h(v7);drop_i(v8);(void*)((&v9)[0]);});int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);uint64_t v10=ptl_aot_host(c->rt,1,(uint64_t[]){(uint64_t)(uintptr_t)(v4),(uint64_t)(uintptr_t)(v5)}); check(c);drop_h(v4);drop_h(v5);(void*)((&v10)[0]);});drop_h(l2); l2=v3;live2=true;}
{void* v11=l2; l3=v11;live3=true;}
({void* v12=copy_h(l3);int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);uint64_t v13=ptl_aot_host(c->rt,2,(uint64_t[]){(uint64_t)(uintptr_t)(v12)}); check(c);drop_h(v12);(void)0;});
int_check(c,overflow);if(__builtin_expect(float_overflow,0))fault(c);drop_i(l0);drop_f(l1);drop_h(l2);return;

int_check(c,overflow);if(__builtin_expect(float_overflow,0))fault(c);drop_i(l0);drop_f(l1);drop_h(l2);return;
}
static int dispatch(void*rt,uint32_t id,const uint64_t *restrict args,uint64_t *restrict result,uint32_t depth){if(!rt){switch(id){case 0:return 0;
case 1:return 0;
case 2:return 0;
case 3:return 0;
default:return 2;}}Context context={.rt=rt,.depth=depth};Context*c=&context;if(setjmp(c->trap))return 1;switch(id){
case 0:{
double ret=fn0(c,depth+1,(int64_t)(args[0]),(int64_t)(args[1]));
c->float_fault|=!isfinite(ret);
result[0]=bits(ret);
float_check(c);return 0;}
case 1:{
List* ret=fn1(c,depth+1,(List*)(args[0]),(bool)(args[1]));
result[0]=(uint64_t)(uintptr_t)(ret);
drop_l0((List*)(args[0]));float_check(c);return 0;}
case 2:{
double ret=fn2(c,depth+1,(int64_t)(args[0]));
c->float_fault|=!isfinite(ret);
result[0]=bits(ret);
float_check(c);return 0;}
case 3:{
fn3(c,depth+1);
float_check(c);return 0;}
default:return 2;}}
int main(void){return ptl_aot_run("fn a(i: int, j: int) -> float\012    let n = i + j\012    return 1.0 / (n * (n + 1) // 2 + i + 1)\012end\012fn multiply(u: list[float], transpose: bool) -> list[float]\012    var v = [0.0] * len(u)\012    for i in range(len(u))\012        var s = 0.0\012        for j in range(len(u))\012            if transpose\012                s += a(j, i) * u[j]\012            else\012                s += a(i, j) * u[j]\012            end\012        end\012        v[i] = s\012    end\012    return v\012end\012fn work(n: int) -> float\012    var u = [1.0] * n\012    var v = [0.0] * n\012    for k in range(10)\012        v = multiply(multiply(u, False), True)\012        u = multiply(multiply(v, False), True)\012    end\012    var uv = 0.0\012    var vv = 0.0\012    for i in range(n)\012        uv += u[i] * v[i]\012        vv += v[i] * v[i]\012    end\012    return math.sqrt(uv / vv)\012end\012print(f\"{work(300):.9f}\")\012", 815, "/root/PotatoLang/bench/native/spectral-norm.ptl", dispatch, (const unsigned char*)"\001\000\000\000\001\000\000\000\000\000\000\000\000\003\000\000\000\006\000\000\000\146\157\162\155\141\164\003\000\000\000\001\000\000\000\000\006\000\000\000\000\000\000\000\000\000\001\006\000\000\000\000\010\000\000\000\142\151\156\141\162\171\056\053\002\000\000\000\006\000\000\000\000\006\000\000\000\000\001\006\000\000\000\000\005\000\000\000\160\162\151\156\164\001\000\000\000\006\000\000\000\000\000", 103, 3);}
