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
static int64_t fn0b(Context*c,uint32_t depth,int64_t l0);
static void fn1(Context*c,uint32_t depth);
static int64_t fn0(Context*c,uint32_t depth,int64_t l0){if(depth>1001)fault(c);
bool overflow=false;
bool float_overflow=false;
bool bounded=(l0>=0&&l0<=INT64_C(1000000000));
int64_t l1={0};
int64_t l2={0};
double l3={0};
int64_t l4={0};
double l5={0};
double l6={0};
double l7={0};
int64_t l8={0};
double l9={0};
int64_t l10={0};
bool l11={0};
int64_t l12={0};
bool l13={0};
double l14={0};
bool l15={0};
double l16={0};
double l17={0};
double l18={0};
int64_t l19={0};
bool l20={0};
int64_t l21={0};
int64_t l22={0};
int64_t l23={0};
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
bool live22=false;
bool live23=false;
{int64_t v0=INT64_C(0);drop_i(l1); l1=v0;live1=true;}
{int64_t v1=l0; l23=v1;live23=true;}
{int64_t lo2=INT64_C(0),hi2=copy_i(l23),step2=INT64_C(1);if(!step2)fault(c);for(int64_t counter2=lo2;counter2<hi2;++counter2){l2=counter2;live2=true;{double v3=({ double v12=({ double v9=({ double v5=2.00000000000000000e0; double v6=({ int64_t v4=copy_i(l2); (double)v4; }); double v7=v5*v6; drop_f(v5); drop_f(v6); v7; }); double v10=({ int64_t v8=copy_i(l0); (double)v8; }); double v11=v9/v10; drop_f(v9); drop_f(v10); v11; }); double v13=1.00000000000000000e0; double v14=dfinite(&float_overflow,v12-v13,v12,v13); drop_f(v12); drop_f(v13); v14; });drop_f(l3); l3=v3;live3=true;}
{int64_t v15=l0; l22=v15;live22=true;}
{int64_t lo16=INT64_C(0),hi16=copy_i(l22),step16=INT64_C(1);if(!step16)fault(c);for(int64_t counter16=lo16;counter16<hi16;++counter16){l4=counter16;live4=true;{double v17=({ double v26=({ double v23=({ double v19=2.00000000000000000e0; double v20=({ int64_t v18=copy_i(l4); (double)v18; }); double v21=v19*v20; drop_f(v19); drop_f(v20); v21; }); double v24=({ int64_t v22=copy_i(l0); (double)v22; }); double v25=v23/v24; drop_f(v23); drop_f(v24); v25; }); double v27=1.50000000000000000e0; double v28=dfinite(&float_overflow,v26-v27,v26,v27); drop_f(v26); drop_f(v27); v28; });drop_f(l5); l5=v17;live5=true;}
{double v29=0.00000000000000000e0;drop_f(l6); l6=v29;live6=true;}
{double v30=0.00000000000000000e0;drop_f(l7); l7=v30;live7=true;}
{int64_t v31=INT64_C(0);drop_i(l8); l8=v31;live8=true;}
while(true){{int64_t v32=l8; l10=v32;live10=true;}
{int64_t v33=INT64_C(50);drop_i(l12); l12=v33;live12=true;}
{bool v34=({ int64_t v35=copy_i(l10); int64_t v36=copy_i(l12); bool v37=(v35 < v36); drop_i(v35); drop_i(v36); v37; });drop_b(l13); l13=v34;live13=true;}
if(copy_b(l13)){{double v38=({ double v45=({ double v39=copy_f(l6); double v40=copy_f(l6); double v41=v39*v40; drop_f(v39); drop_f(v40); v41; }); double v46=({ double v42=copy_f(l7); double v43=copy_f(l7); double v44=v42*v43; drop_f(v42); drop_f(v43); v44; }); double v47=v45+v46; drop_f(v45); drop_f(v46); v47; });drop_f(l14); l14=v38;live14=true;}
{double v48=4.00000000000000000e0;drop_f(l16); l16=v48;live16=true;}
{bool v49=({double v50=copy_f(l14);bool v51=(v50 <= 4.00000000000000000e0);if(__builtin_expect(!v51,0))dfinite(&float_overflow,v50,v50,v50);v51;});drop_b(l13); l13=v49;live13=true;}
}else{}
if(({ bool v52=copy_b(l13); (!v52); })){break;
}else{}
{double v53=({ double v63=({ double v60=({ double v54=copy_f(l6); double v55=copy_f(l6); double v56=v54*v55; drop_f(v54); drop_f(v55); v56; }); double v61=({ double v57=copy_f(l7); double v58=copy_f(l7); double v59=v57*v58; drop_f(v57); drop_f(v58); v59; }); double v62=v60-v61; drop_f(v60); drop_f(v61); v62; }); double v64=copy_f(l5); double v65=v63+v64; drop_f(v63); drop_f(v64); v65; });drop_f(l9); l9=v53;live9=true;}
{double v66=({ double v73=({ double v70=({ double v67=2.00000000000000000e0; double v68=copy_f(l6); double v69=v67*v68; drop_f(v67); drop_f(v68); v69; }); double v71=copy_f(l7); double v72=v70*v71; drop_f(v70); drop_f(v71); v72; }); double v74=copy_f(l3); double v75=v73+v74; drop_f(v73); drop_f(v74); v75; });drop_f(l17); l17=v66;live17=true;}
{double v76=copy_f(l17); drop_f(l7); l7=v76;}
live7=true;
{double v77=l9; l18=v77;live18=true;}
{double v78=copy_f(l18); drop_f(l6); l6=v78;}
live6=true;
{int64_t v79=({ int64_t v80=copy_i(l8); int64_t v81=INT64_C(1); int64_t v82=(bounded?(v80+v81):dadd(&overflow,v80,v81)); drop_i(v80); drop_i(v81); v82; }); drop_i(l8); l8=v79;}
live8=true;
}dfinite(&float_overflow,l6,l6,l6);dfinite(&float_overflow,l7,l7,l7);int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);
{int64_t v84=l8; l19=v84;live19=true;}
{int64_t v85=INT64_C(50);drop_i(l21); l21=v85;live21=true;}
if(({ int64_t v86=copy_i(l19); int64_t v87=copy_i(l21); bool v88=(v86 == v87); drop_i(v86); drop_i(v87); v88; })){{int64_t v89=({ int64_t v90=copy_i(l1); int64_t v91=INT64_C(1); int64_t v92=dadd(&overflow,v90,v91); drop_i(v90); drop_i(v91); v92; }); drop_i(l1); l1=v89;}
live1=true;
}else{}
}}
if(__builtin_expect(overflow|float_overflow,0))fault(c);}int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);}
{int64_t v93=copy_i(l1);int_check(c,overflow);if(__builtin_expect(float_overflow,0))fault(c);drop_i(l0);drop_i(l1);drop_i(l2);drop_f(l3);drop_i(l4);drop_f(l5);drop_f(l6);drop_f(l7);drop_i(l8);drop_f(l9);drop_b(l11);drop_i(l12);drop_b(l13);drop_f(l14);drop_b(l15);drop_f(l16);drop_f(l17);drop_b(l20);drop_i(l21);return v93;}

int_check(c,overflow);if(__builtin_expect(float_overflow,0))fault(c);drop_i(l0);drop_i(l1);drop_i(l2);drop_f(l3);drop_i(l4);drop_f(l5);drop_f(l6);drop_f(l7);drop_i(l8);drop_f(l9);drop_b(l11);drop_i(l12);drop_b(l13);drop_f(l14);drop_b(l15);drop_f(l16);drop_f(l17);drop_b(l20);drop_i(l21);fault(c);return (int64_t){0};
}
static int64_t fn0b(Context*c,uint32_t depth,int64_t l0){if(depth>1001)fault(c);
bool overflow=false;
bool float_overflow=false;
const bool bounded=true;
int64_t l1={0};
int64_t l2={0};
double l3={0};
int64_t l4={0};
double l5={0};
double l6={0};
double l7={0};
int64_t l8={0};
double l9={0};
int64_t l10={0};
bool l11={0};
int64_t l12={0};
bool l13={0};
double l14={0};
bool l15={0};
double l16={0};
double l17={0};
double l18={0};
int64_t l19={0};
bool l20={0};
int64_t l21={0};
int64_t l22={0};
int64_t l23={0};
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
bool live22=false;
bool live23=false;
{int64_t v0=INT64_C(0);drop_i(l1); l1=v0;live1=true;}
{int64_t v1=l0; l23=v1;live23=true;}
{int64_t lo2=INT64_C(0),hi2=copy_i(l23),step2=INT64_C(1);if(!step2)fault(c);for(int64_t counter2=lo2;counter2<hi2;++counter2){l2=counter2;live2=true;{double v3=({ double v12=({ double v9=({ double v5=2.00000000000000000e0; double v6=({ int64_t v4=copy_i(l2); (double)v4; }); double v7=v5*v6; drop_f(v5); drop_f(v6); v7; }); double v10=({ int64_t v8=copy_i(l0); (double)v8; }); double v11=v9/v10; drop_f(v9); drop_f(v10); v11; }); double v13=1.00000000000000000e0; double v14=dfinite(&float_overflow,v12-v13,v12,v13); drop_f(v12); drop_f(v13); v14; });drop_f(l3); l3=v3;live3=true;}
{int64_t v15=l0; l22=v15;live22=true;}
{int64_t lo16=INT64_C(0),hi16=copy_i(l22),step16=INT64_C(1);if(!step16)fault(c);for(int64_t counter16=lo16;counter16<hi16;++counter16){l4=counter16;live4=true;{double v17=({ double v26=({ double v23=({ double v19=2.00000000000000000e0; double v20=({ int64_t v18=copy_i(l4); (double)v18; }); double v21=v19*v20; drop_f(v19); drop_f(v20); v21; }); double v24=({ int64_t v22=copy_i(l0); (double)v22; }); double v25=v23/v24; drop_f(v23); drop_f(v24); v25; }); double v27=1.50000000000000000e0; double v28=dfinite(&float_overflow,v26-v27,v26,v27); drop_f(v26); drop_f(v27); v28; });drop_f(l5); l5=v17;live5=true;}
{double v29=0.00000000000000000e0;drop_f(l6); l6=v29;live6=true;}
{double v30=0.00000000000000000e0;drop_f(l7); l7=v30;live7=true;}
{int64_t v31=INT64_C(0);drop_i(l8); l8=v31;live8=true;}
while(true){{int64_t v32=l8; l10=v32;live10=true;}
{int64_t v33=INT64_C(50);drop_i(l12); l12=v33;live12=true;}
{bool v34=({ int64_t v35=copy_i(l10); int64_t v36=copy_i(l12); bool v37=(v35 < v36); drop_i(v35); drop_i(v36); v37; });drop_b(l13); l13=v34;live13=true;}
if(copy_b(l13)){{double v38=({ double v45=({ double v39=copy_f(l6); double v40=copy_f(l6); double v41=v39*v40; drop_f(v39); drop_f(v40); v41; }); double v46=({ double v42=copy_f(l7); double v43=copy_f(l7); double v44=v42*v43; drop_f(v42); drop_f(v43); v44; }); double v47=v45+v46; drop_f(v45); drop_f(v46); v47; });drop_f(l14); l14=v38;live14=true;}
{double v48=4.00000000000000000e0;drop_f(l16); l16=v48;live16=true;}
{bool v49=({double v50=copy_f(l14);bool v51=(v50 <= 4.00000000000000000e0);if(__builtin_expect(!v51,0))dfinite(&float_overflow,v50,v50,v50);v51;});drop_b(l13); l13=v49;live13=true;}
}else{}
if(({ bool v52=copy_b(l13); (!v52); })){break;
}else{}
{double v53=({ double v63=({ double v60=({ double v54=copy_f(l6); double v55=copy_f(l6); double v56=v54*v55; drop_f(v54); drop_f(v55); v56; }); double v61=({ double v57=copy_f(l7); double v58=copy_f(l7); double v59=v57*v58; drop_f(v57); drop_f(v58); v59; }); double v62=v60-v61; drop_f(v60); drop_f(v61); v62; }); double v64=copy_f(l5); double v65=v63+v64; drop_f(v63); drop_f(v64); v65; });drop_f(l9); l9=v53;live9=true;}
{double v66=({ double v73=({ double v70=({ double v67=2.00000000000000000e0; double v68=copy_f(l6); double v69=v67*v68; drop_f(v67); drop_f(v68); v69; }); double v71=copy_f(l7); double v72=v70*v71; drop_f(v70); drop_f(v71); v72; }); double v74=copy_f(l3); double v75=v73+v74; drop_f(v73); drop_f(v74); v75; });drop_f(l17); l17=v66;live17=true;}
{double v76=copy_f(l17); drop_f(l7); l7=v76;}
live7=true;
{double v77=l9; l18=v77;live18=true;}
{double v78=copy_f(l18); drop_f(l6); l6=v78;}
live6=true;
{int64_t v79=({ int64_t v80=copy_i(l8); int64_t v81=INT64_C(1); int64_t v82=(bounded?(v80+v81):dadd(&overflow,v80,v81)); drop_i(v80); drop_i(v81); v82; }); drop_i(l8); l8=v79;}
live8=true;
}dfinite(&float_overflow,l6,l6,l6);dfinite(&float_overflow,l7,l7,l7);int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);
{int64_t v84=l8; l19=v84;live19=true;}
{int64_t v85=INT64_C(50);drop_i(l21); l21=v85;live21=true;}
if(({ int64_t v86=copy_i(l19); int64_t v87=copy_i(l21); bool v88=(v86 == v87); drop_i(v86); drop_i(v87); v88; })){{int64_t v89=({ int64_t v90=copy_i(l1); int64_t v91=INT64_C(1); int64_t v92=dadd(&overflow,v90,v91); drop_i(v90); drop_i(v91); v92; }); drop_i(l1); l1=v89;}
live1=true;
}else{}
}}
if(__builtin_expect(overflow|float_overflow,0))fault(c);}int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);}
{int64_t v93=copy_i(l1);int_check(c,overflow);if(__builtin_expect(float_overflow,0))fault(c);drop_i(l0);drop_i(l1);drop_i(l2);drop_f(l3);drop_i(l4);drop_f(l5);drop_f(l6);drop_f(l7);drop_i(l8);drop_f(l9);drop_b(l11);drop_i(l12);drop_b(l13);drop_f(l14);drop_b(l15);drop_f(l16);drop_f(l17);drop_b(l20);drop_i(l21);return v93;}

int_check(c,overflow);if(__builtin_expect(float_overflow,0))fault(c);drop_i(l0);drop_i(l1);drop_i(l2);drop_f(l3);drop_i(l4);drop_f(l5);drop_f(l6);drop_f(l7);drop_i(l8);drop_f(l9);drop_b(l11);drop_i(l12);drop_b(l13);drop_f(l14);drop_b(l15);drop_f(l16);drop_f(l17);drop_b(l20);drop_i(l21);fault(c);return (int64_t){0};
}
static void fn1(Context*c,uint32_t depth){if(depth>1001)fault(c);
bool overflow=false;
bool bounded=true;
int64_t l0={0};
int64_t l1={0};
bool live0=false;
bool live1=false;
{int64_t v0=INT64_C(400);drop_i(l0); l0=v0;live0=true;}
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
int main(void){return ptl_aot_run("fn work(n: int) -> int\012    var checksum = 0\012    for y in range(n)\012        let ci = 2.0 * y / n - 1.0\012        for x in range(n)\012            let cr = 2.0 * x / n - 1.5\012            var zr = 0.0\012            var zi = 0.0\012            var k = 0\012            while k < 50 and zr * zr + zi * zi <= 4.0\012                let next_r = zr * zr - zi * zi + cr\012                zi = 2.0 * zr * zi + ci\012                zr = next_r\012                k += 1\012            end\012            if k == 50\012                checksum += 1\012            end\012        end\012    end\012    return checksum\012end\012print(work(400))\012", 581, "/root/PotatoLang/bench/native/mandelbrot.ptl", dispatch, (const unsigned char*)"\000\000\000\000\000\000\000\000\001\000\000\000\005\000\000\000\160\162\151\156\164\001\000\000\000\000\000\000\000\000\000", 31, 1);}
