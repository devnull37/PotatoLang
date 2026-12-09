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
static double fn0(Context*c,uint32_t depth,int64_t l0);
static void fn1(Context*c,uint32_t depth);
static double fn0(Context*c,uint32_t depth,int64_t l0){if(depth>1001)fault(c);
bool overflow=false;
bool bounded=(l0>=0&&l0<=INT64_C(1000000000));
List* l1={0};
List* l2={0};
List* l3={0};
List* l4={0};
int64_t l5={0};
int64_t l6={0};
int64_t l7={0};
double l8={0};
double l9={0};
double l10={0};
double l11={0};
double l12={0};
double l13={0};
double l14={0};
double l15={0};
double l16={0};
double l17={0};
double l18={0};
double l19={0};
double l20={0};
double l21={0};
double l22={0};
double l23={0};
double l24={0};
double l25={0};
double l26={0};
double l27={0};
double l28={0};
double l29={0};
double l30={0};
double l31={0};
double l32={0};
double l33={0};
double l34={0};
double l35={0};
int64_t l36={0};
int64_t l37={0};
int64_t l38={0};
int64_t l39={0};
int64_t l40={0};
int64_t l41={0};
int64_t l42={0};
int64_t l43={0};
int64_t l44={0};
int64_t l45={0};
int64_t l46={0};
int64_t l47={0};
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
bool live24=false;
bool live25=false;
bool live26=false;
bool live27=false;
bool live28=false;
bool live29=false;
bool live30=false;
bool live31=false;
bool live32=false;
bool live33=false;
bool live34=false;
bool live35=false;
bool live36=false;
bool live37=false;
bool live38=false;
bool live39=false;
bool live40=false;
bool live41=false;
bool live42=false;
bool live43=false;
bool live44=false;
bool live45=false;
bool live46=false;
bool live47=false;
{double v0=0.00000000000000000e0;drop_f(l13); l13=v0;live13=true;}
{double v1=1.00000000000000000e0;drop_f(l14); l14=v1;live14=true;}
{double v2=({ double v3=1.00000000000000000e0; (-v3); });drop_f(l15); l15=v2;live15=true;}
{double v4=0.00000000000000000e0;drop_f(l16); l16=v4;live16=true;}
{double v5=0.00000000000000000e0;drop_f(l17); l17=v5;live17=true;}
{List* v6=({int_check(c,overflow);List *v7=new_list(c,0,5);((double*)(v7+1))[0]=copy_f(l13);((double*)(v7+1))[1]=copy_f(l14);((double*)(v7+1))[2]=copy_f(l15);((double*)(v7+1))[3]=copy_f(l16);((double*)(v7+1))[4]=copy_f(l17);v7;});drop_l0(l1); l1=v6;live1=true;}
{double v8=0.00000000000000000e0;drop_f(l18); l18=v8;live18=true;}
{double v9=0.00000000000000000e0;drop_f(l19); l19=v9;live19=true;}
{double v10=0.00000000000000000e0;drop_f(l20); l20=v10;live20=true;}
{double v11=1.00000000000000000e0;drop_f(l21); l21=v11;live21=true;}
{double v12=({ double v13=1.00000000000000000e0; (-v13); });drop_f(l22); l22=v12;live22=true;}
{List* v14=({int_check(c,overflow);List *v15=new_list(c,0,5);((double*)(v15+1))[0]=copy_f(l18);((double*)(v15+1))[1]=copy_f(l19);((double*)(v15+1))[2]=copy_f(l20);((double*)(v15+1))[3]=copy_f(l21);((double*)(v15+1))[4]=copy_f(l22);v15;});drop_l0(l2); l2=v14;live2=true;}
{double v16=0.00000000000000000e0;drop_f(l23); l23=v16;live23=true;}
{double v17=0.00000000000000000e0;drop_f(l24); l24=v17;live24=true;}
{double v18=0.00000000000000000e0;drop_f(l25); l25=v18;live25=true;}
{double v19=({ double v20=5.00000000000000000e-1; (-v20); });drop_f(l26); l26=v19;live26=true;}
{double v21=5.00000000000000000e-1;drop_f(l27); l27=v21;live27=true;}
{List* v22=({int_check(c,overflow);List *v23=new_list(c,0,5);((double*)(v23+1))[0]=copy_f(l23);((double*)(v23+1))[1]=copy_f(l24);((double*)(v23+1))[2]=copy_f(l25);((double*)(v23+1))[3]=copy_f(l26);((double*)(v23+1))[4]=copy_f(l27);v23;});drop_l0(l3); l3=v22;live3=true;}
{double v24=0.00000000000000000e0;drop_f(l28); l28=v24;live28=true;}
{double v25=5.00000000000000000e-1;drop_f(l29); l29=v25;live29=true;}
{double v26=({ double v27=5.00000000000000000e-1; (-v27); });drop_f(l30); l30=v26;live30=true;}
{double v28=0.00000000000000000e0;drop_f(l31); l31=v28;live31=true;}
{double v29=0.00000000000000000e0;drop_f(l32); l32=v29;live32=true;}
{List* v30=({int_check(c,overflow);List *v31=new_list(c,0,5);((double*)(v31+1))[0]=copy_f(l28);((double*)(v31+1))[1]=copy_f(l29);((double*)(v31+1))[2]=copy_f(l30);((double*)(v31+1))[3]=copy_f(l31);((double*)(v31+1))[4]=copy_f(l32);v31;});drop_l0(l4); l4=v30;live4=true;}
{int64_t v32=l0; l46=v32;live46=true;}
{int64_t lo33=INT64_C(0),hi33=copy_i(l46),step33=INT64_C(1);if(!step33)fault(c);for(int64_t counter33=lo33;counter33<hi33;++counter33){l5=counter33;live5=true;{int64_t v34=INT64_C(5);drop_i(l42); l42=v34;live42=true;}
{int64_t lo35=INT64_C(0),hi35=copy_i(l42),step35=INT64_C(1);if(!step35)fault(c);for(int64_t counter35=lo35;counter35<hi35;++counter35){l6=counter35;live6=true;{int64_t v36=({ int64_t v37=copy_i(l6); int64_t v38=INT64_C(1); int64_t v39=(bounded?(v37+v38):dadd(&overflow,v37,v38)); drop_i(v37); drop_i(v38); v39; });drop_i(l40); l40=v36;live40=true;}
{int64_t v40=INT64_C(5);drop_i(l41); l41=v40;live41=true;}
{int64_t lo41=copy_i(l40),hi41=copy_i(l41),step41=INT64_C(1);if(!step41)fault(c);for(int64_t counter41=lo41;counter41<hi41;++counter41){l7=counter41;live7=true;{double v42=({ double v49=({List *v43=l1;int64_t v44=copy_i(l6);double *restrict data=(double*)(v43+1);double v45=copy_f(data[(bounded?v44:index_at(c,v44,v43->len))]); v45;}); double v50=({List *v46=l1;int64_t v47=copy_i(l7);double *restrict data=(double*)(v46+1);double v48=copy_f(data[(bounded?v47:index_at(c,v47,v46->len))]); v48;}); double v51=ptl_finite(c,v49-v50,v49,v50); drop_f(v49); drop_f(v50); v51; });drop_f(l8); l8=v42;live8=true;}
{double v52=({ double v59=({List *v53=l2;int64_t v54=copy_i(l6);double *restrict data=(double*)(v53+1);double v55=copy_f(data[(bounded?v54:index_at(c,v54,v53->len))]); v55;}); double v60=({List *v56=l2;int64_t v57=copy_i(l7);double *restrict data=(double*)(v56+1);double v58=copy_f(data[(bounded?v57:index_at(c,v57,v56->len))]); v58;}); double v61=ptl_finite(c,v59-v60,v59,v60); drop_f(v59); drop_f(v60); v61; });drop_f(l9); l9=v52;live9=true;}
{double v62=({ double v72=({ double v69=({ double v63=copy_f(l8); double v64=copy_f(l8); double v65=ptl_finite(c,v63*v64,v63,v64); drop_f(v63); drop_f(v64); v65; }); double v70=({ double v66=copy_f(l9); double v67=copy_f(l9); double v68=ptl_finite(c,v66*v67,v66,v67); drop_f(v66); drop_f(v67); v68; }); double v71=ptl_finite(c,v69+v70,v69,v70); drop_f(v69); drop_f(v70); v71; }); double v73=1.00000000000000002e-2; double v74=ptl_finite(c,v72+v73,v72,v73); drop_f(v72); drop_f(v73); v74; });drop_f(l10); l10=v62;live10=true;}
{double v75=1.00000000000000002e-3;drop_f(l35); l35=v75;live35=true;}
{double v76=l10; l34=v76;live34=true;}
{double v77=l10; l33=v77;live33=true;}
{double v78=({ double v83=copy_f(l35); double v84=({ double v80=copy_f(l34); double v81=({ double v79=copy_f(l33); ptl_finite(c,sqrt(v79),v79,0); }); double v82=ptl_finite(c,v80*v81,v80,v81); drop_f(v80); drop_f(v81); v82; }); double v85=fdiv(c,v83,v84); drop_f(v83); drop_f(v84); v85; });drop_f(l11); l11=v78;live11=true;}
{int64_t v86=l6; l36=v86;live36=true;}
{double v87=({ double v94=({List *v88=l3;int64_t v89=copy_i(l36);double *restrict data=(double*)(v88+1);double v90=copy_f(data[(bounded?v89:index_at(c,v89,v88->len))]); v90;}); double v95=({ double v91=copy_f(l8); double v92=copy_f(l11); double v93=ptl_finite(c,v91*v92,v91,v92); drop_f(v91); drop_f(v92); v93; }); double v96=ptl_finite(c,v94-v95,v94,v95); drop_f(v94); drop_f(v95); v96; });int64_t v97=(bounded?copy_i(l36):index_at(c,copy_i(l36),(l3)->len));if((l3)->rc!=1){int_check(c,overflow);}l3=unique(c,l3,false); drop_f(((double*)(l3+1))[v97]); ((double*)(l3+1))[v97]=v87;}
{int64_t v98=l7; l37=v98;live37=true;}
{double v99=({ double v106=({List *v100=l3;int64_t v101=copy_i(l37);double *restrict data=(double*)(v100+1);double v102=copy_f(data[(bounded?v101:index_at(c,v101,v100->len))]); v102;}); double v107=({ double v103=copy_f(l8); double v104=copy_f(l11); double v105=ptl_finite(c,v103*v104,v103,v104); drop_f(v103); drop_f(v104); v105; }); double v108=ptl_finite(c,v106+v107,v106,v107); drop_f(v106); drop_f(v107); v108; });int64_t v109=(bounded?copy_i(l37):index_at(c,copy_i(l37),(l3)->len));if((l3)->rc!=1){int_check(c,overflow);}l3=unique(c,l3,false); drop_f(((double*)(l3+1))[v109]); ((double*)(l3+1))[v109]=v99;}
{int64_t v110=l6; l38=v110;live38=true;}
{double v111=({ double v118=({List *v112=l4;int64_t v113=copy_i(l38);double *restrict data=(double*)(v112+1);double v114=copy_f(data[(bounded?v113:index_at(c,v113,v112->len))]); v114;}); double v119=({ double v115=copy_f(l9); double v116=copy_f(l11); double v117=ptl_finite(c,v115*v116,v115,v116); drop_f(v115); drop_f(v116); v117; }); double v120=ptl_finite(c,v118-v119,v118,v119); drop_f(v118); drop_f(v119); v120; });int64_t v121=(bounded?copy_i(l38):index_at(c,copy_i(l38),(l4)->len));if((l4)->rc!=1){int_check(c,overflow);}l4=unique(c,l4,false); drop_f(((double*)(l4+1))[v121]); ((double*)(l4+1))[v121]=v111;}
{int64_t v122=l7; l39=v122;live39=true;}
{double v123=({ double v130=({List *v124=l4;int64_t v125=copy_i(l39);double *restrict data=(double*)(v124+1);double v126=copy_f(data[(bounded?v125:index_at(c,v125,v124->len))]); v126;}); double v131=({ double v127=copy_f(l9); double v128=copy_f(l11); double v129=ptl_finite(c,v127*v128,v127,v128); drop_f(v127); drop_f(v128); v129; }); double v132=ptl_finite(c,v130+v131,v130,v131); drop_f(v130); drop_f(v131); v132; });int64_t v133=(bounded?copy_i(l39):index_at(c,copy_i(l39),(l4)->len));if((l4)->rc!=1){int_check(c,overflow);}l4=unique(c,l4,false); drop_f(((double*)(l4+1))[v133]); ((double*)(l4+1))[v133]=v123;}
}int_check(c,overflow);}
}int_check(c,overflow);}
{int64_t v134=INT64_C(5);drop_i(l45); l45=v134;live45=true;}
{int64_t lo135=INT64_C(0),hi135=copy_i(l45),step135=INT64_C(1);if(!step135)fault(c);for(int64_t counter135=lo135;counter135<hi135;++counter135){l6=counter135;live6=true;{int64_t v136=l6; l43=v136;live43=true;}
{double v137=({ double v147=({List *v138=l1;int64_t v139=copy_i(l43);double *restrict data=(double*)(v138+1);double v140=copy_f(data[(bounded?v139:index_at(c,v139,v138->len))]); v140;}); double v148=({ double v144=1.00000000000000002e-3; double v145=({List *v141=l3;int64_t v142=copy_i(l6);double *restrict data=(double*)(v141+1);double v143=copy_f(data[(bounded?v142:index_at(c,v142,v141->len))]); v143;}); double v146=ptl_finite(c,v144*v145,v144,v145); drop_f(v144); drop_f(v145); v146; }); double v149=ptl_finite(c,v147+v148,v147,v148); drop_f(v147); drop_f(v148); v149; });int64_t v150=(bounded?copy_i(l43):index_at(c,copy_i(l43),(l1)->len));if((l1)->rc!=1){int_check(c,overflow);}l1=unique(c,l1,false); drop_f(((double*)(l1+1))[v150]); ((double*)(l1+1))[v150]=v137;}
{int64_t v151=l6; l44=v151;live44=true;}
{double v152=({ double v162=({List *v153=l2;int64_t v154=copy_i(l44);double *restrict data=(double*)(v153+1);double v155=copy_f(data[(bounded?v154:index_at(c,v154,v153->len))]); v155;}); double v163=({ double v159=1.00000000000000002e-3; double v160=({List *v156=l4;int64_t v157=copy_i(l6);double *restrict data=(double*)(v156+1);double v158=copy_f(data[(bounded?v157:index_at(c,v157,v156->len))]); v158;}); double v161=ptl_finite(c,v159*v160,v159,v160); drop_f(v159); drop_f(v160); v161; }); double v164=ptl_finite(c,v162+v163,v162,v163); drop_f(v162); drop_f(v163); v164; });int64_t v165=(bounded?copy_i(l44):index_at(c,copy_i(l44),(l2)->len));if((l2)->rc!=1){int_check(c,overflow);}l2=unique(c,l2,false); drop_f(((double*)(l2+1))[v165]); ((double*)(l2+1))[v165]=v152;}
}int_check(c,overflow);}
}int_check(c,overflow);}
{double v166=0.00000000000000000e0;drop_f(l12); l12=v166;live12=true;}
{int64_t v167=INT64_C(5);drop_i(l47); l47=v167;live47=true;}
{int64_t lo168=INT64_C(0),hi168=copy_i(l47),step168=INT64_C(1);if(!step168)fault(c);for(int64_t counter168=lo168;counter168<hi168;++counter168){l6=counter168;live6=true;{double v169=({ double v191=copy_f(l12); double v192=({ double v188=({ double v176=({List *v170=l1;int64_t v171=copy_i(l6);double *restrict data=(double*)(v170+1);double v172=copy_f(data[(bounded?v171:index_at(c,v171,v170->len))]); v172;}); double v177=({List *v173=l1;int64_t v174=copy_i(l6);double *restrict data=(double*)(v173+1);double v175=copy_f(data[(bounded?v174:index_at(c,v174,v173->len))]); v175;}); double v178=ptl_finite(c,v176*v177,v176,v177); drop_f(v176); drop_f(v177); v178; }); double v189=({ double v185=({List *v179=l2;int64_t v180=copy_i(l6);double *restrict data=(double*)(v179+1);double v181=copy_f(data[(bounded?v180:index_at(c,v180,v179->len))]); v181;}); double v186=({List *v182=l2;int64_t v183=copy_i(l6);double *restrict data=(double*)(v182+1);double v184=copy_f(data[(bounded?v183:index_at(c,v183,v182->len))]); v184;}); double v187=ptl_finite(c,v185*v186,v185,v186); drop_f(v185); drop_f(v186); v187; }); double v190=ptl_finite(c,v188+v189,v188,v189); drop_f(v188); drop_f(v189); v190; }); double v193=ptl_finite(c,v191+v192,v191,v192); drop_f(v191); drop_f(v192); v193; }); drop_f(l12); l12=v169;}
live12=true;
}int_check(c,overflow);}
{double v194=copy_f(l12);int_check(c,overflow);drop_i(l0);drop_l0(l1);drop_l0(l2);drop_l0(l3);drop_l0(l4);drop_i(l5);drop_i(l6);drop_i(l7);drop_f(l8);drop_f(l9);drop_f(l10);drop_f(l11);drop_f(l12);drop_f(l13);drop_f(l14);drop_f(l15);drop_f(l16);drop_f(l17);drop_f(l18);drop_f(l19);drop_f(l20);drop_f(l21);drop_f(l22);drop_f(l23);drop_f(l24);drop_f(l25);drop_f(l26);drop_f(l27);drop_f(l28);drop_f(l29);drop_f(l30);drop_f(l31);drop_f(l32);drop_f(l35);drop_i(l40);drop_i(l41);drop_i(l42);drop_i(l45);drop_i(l47);return v194;}

int_check(c,overflow);drop_i(l0);drop_l0(l1);drop_l0(l2);drop_l0(l3);drop_l0(l4);drop_i(l5);drop_i(l6);drop_i(l7);drop_f(l8);drop_f(l9);drop_f(l10);drop_f(l11);drop_f(l12);drop_f(l13);drop_f(l14);drop_f(l15);drop_f(l16);drop_f(l17);drop_f(l18);drop_f(l19);drop_f(l20);drop_f(l21);drop_f(l22);drop_f(l23);drop_f(l24);drop_f(l25);drop_f(l26);drop_f(l27);drop_f(l28);drop_f(l29);drop_f(l30);drop_f(l31);drop_f(l32);drop_f(l35);drop_i(l40);drop_i(l41);drop_i(l42);drop_i(l45);drop_i(l47);fault(c);return (double){0};
}
static void fn1(Context*c,uint32_t depth){if(depth>1001)fault(c);
bool overflow=false;
bool bounded=true;
int64_t l0={0};
double l1={0};
void* l2={0};
void* l3={0};
bool live0=false;
bool live1=false;
bool live2=false;
bool live3=false;
{int64_t v0=INT64_C(20000);drop_i(l0); l0=v0;live0=true;}
{double v1=({int64_t v2=copy_i(l0);int_check(c,overflow);fn0(c,depth+1,v2);});drop_f(l1); l1=v1;live1=true;}
{void* v3=({void* v4=ptl_aot_string("",0);void* v5=({double v6=copy_f(l1);void* v7=ptl_aot_string(".9f",3);int64_t v8=INT64_C(0);int_check(c,overflow);uint64_t v9=ptl_aot_host(c->rt,0,(uint64_t[]){bits(v6),(uint64_t)(uintptr_t)(v7),(uint64_t)(v8)}); check(c);drop_f(v6);drop_h(v7);drop_i(v8);(void*)((&v9)[0]);});int_check(c,overflow);uint64_t v10=ptl_aot_host(c->rt,1,(uint64_t[]){(uint64_t)(uintptr_t)(v4),(uint64_t)(uintptr_t)(v5)}); check(c);drop_h(v4);drop_h(v5);(void*)((&v10)[0]);});drop_h(l2); l2=v3;live2=true;}
{void* v11=l2; l3=v11;live3=true;}
({void* v12=copy_h(l3);int_check(c,overflow);uint64_t v13=ptl_aot_host(c->rt,2,(uint64_t[]){(uint64_t)(uintptr_t)(v12)}); check(c);drop_h(v12);(void)0;});
int_check(c,overflow);drop_i(l0);drop_f(l1);drop_h(l2);return;

int_check(c,overflow);drop_i(l0);drop_f(l1);drop_h(l2);return;
}
static int dispatch(void*rt,uint32_t id,const uint64_t *restrict args,uint64_t *restrict result,uint32_t depth){if(!rt){switch(id){case 0:return 0;
case 1:return 0;
default:return 2;}}Context context={.rt=rt,.depth=depth};Context*c=&context;if(setjmp(c->trap))return 1;switch(id){
case 0:{
double ret=fn0(c,depth+1,(int64_t)(args[0]));
result[0]=bits(ret);
return 0;}
case 1:{
fn1(c,depth+1);
return 0;}
default:return 2;}}
int main(void){return ptl_aot_run("fn work(steps: int) -> float\012    var x = [0.0, 1.0, -1.0, 0.0, 0.0]\012    var y = [0.0, 0.0, 0.0, 1.0, -1.0]\012    var vx = [0.0, 0.0, 0.0, -0.5, 0.5]\012    var vy = [0.0, 0.5, -0.5, 0.0, 0.0]\012    for k in range(steps)\012        for i in range(5)\012            for j in range(i + 1, 5)\012                let dx = x[i] - x[j]\012                let dy = y[i] - y[j]\012                let d2 = dx * dx + dy * dy + 0.01\012                let mag = 0.001 / (d2 * math.sqrt(d2))\012                vx[i] -= dx * mag\012                vx[j] += dx * mag\012                vy[i] -= dy * mag\012                vy[j] += dy * mag\012            end\012        end\012        for i in range(5)\012            x[i] += 0.001 * vx[i]\012            y[i] += 0.001 * vy[i]\012        end\012    end\012    var energy = 0.0\012    for i in range(5)\012        energy += x[i] * x[i] + y[i] * y[i]\012    end\012    return energy\012end\012print(f\"{work(20000):.9f}\")\012", 878, "/root/PotatoLang/bench/native/nbody.ptl", dispatch, (const unsigned char*)"\001\000\000\000\001\000\000\000\000\000\000\000\000\003\000\000\000\006\000\000\000\146\157\162\155\141\164\003\000\000\000\001\000\000\000\000\006\000\000\000\000\000\000\000\000\000\001\006\000\000\000\000\010\000\000\000\142\151\156\141\162\171\056\053\002\000\000\000\006\000\000\000\000\006\000\000\000\000\001\006\000\000\000\000\005\000\000\000\160\162\151\156\164\001\000\000\000\006\000\000\000\000\000", 103, 1);}
