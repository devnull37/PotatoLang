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
static double fn0b(Context*c,uint32_t depth,int64_t l0);
static void fn1(Context*c,uint32_t depth);
static double fn0(Context*c,uint32_t depth,int64_t l0){if(depth>1001)fault(c);
bool overflow=false;
bool float_overflow=false;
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
double a2[5]={0};
double a4[5]={0};
double a1[5]={0};
double a3[5]={0};
{double v0=0.00000000000000000e0;drop_f(l13); l13=v0;live13=true;}
{double v1=1.00000000000000000e0;drop_f(l14); l14=v1;live14=true;}
{double v2=({ double v3=1.00000000000000000e0; (-v3); });drop_f(l15); l15=v2;live15=true;}
{double v4=0.00000000000000000e0;drop_f(l16); l16=v4;live16=true;}
{double v5=0.00000000000000000e0;drop_f(l17); l17=v5;live17=true;}
{double v6=copy_f(l13);double v7=copy_f(l14);double v8=({double v9=l15;dfinite(&float_overflow,v9,v9,v9);v9;});double v10=copy_f(l16);double v11=copy_f(l17);a1[0]=v6;a1[1]=v7;a1[2]=v8;a1[3]=v10;a1[4]=v11;live1=true;}
{double v12=0.00000000000000000e0;drop_f(l18); l18=v12;live18=true;}
{double v13=0.00000000000000000e0;drop_f(l19); l19=v13;live19=true;}
{double v14=0.00000000000000000e0;drop_f(l20); l20=v14;live20=true;}
{double v15=1.00000000000000000e0;drop_f(l21); l21=v15;live21=true;}
{double v16=({ double v17=1.00000000000000000e0; (-v17); });drop_f(l22); l22=v16;live22=true;}
{double v18=copy_f(l18);double v19=copy_f(l19);double v20=copy_f(l20);double v21=copy_f(l21);double v22=({double v23=l22;dfinite(&float_overflow,v23,v23,v23);v23;});a2[0]=v18;a2[1]=v19;a2[2]=v20;a2[3]=v21;a2[4]=v22;live2=true;}
{double v24=0.00000000000000000e0;drop_f(l23); l23=v24;live23=true;}
{double v25=0.00000000000000000e0;drop_f(l24); l24=v25;live24=true;}
{double v26=0.00000000000000000e0;drop_f(l25); l25=v26;live25=true;}
{double v27=({ double v28=5.00000000000000000e-1; (-v28); });drop_f(l26); l26=v27;live26=true;}
{double v29=5.00000000000000000e-1;drop_f(l27); l27=v29;live27=true;}
{double v30=copy_f(l23);double v31=copy_f(l24);double v32=copy_f(l25);double v33=({double v34=l26;dfinite(&float_overflow,v34,v34,v34);v34;});double v35=copy_f(l27);a3[0]=v30;a3[1]=v31;a3[2]=v32;a3[3]=v33;a3[4]=v35;live3=true;}
{double v36=0.00000000000000000e0;drop_f(l28); l28=v36;live28=true;}
{double v37=5.00000000000000000e-1;drop_f(l29); l29=v37;live29=true;}
{double v38=({ double v39=5.00000000000000000e-1; (-v39); });drop_f(l30); l30=v38;live30=true;}
{double v40=0.00000000000000000e0;drop_f(l31); l31=v40;live31=true;}
{double v41=0.00000000000000000e0;drop_f(l32); l32=v41;live32=true;}
{double v42=copy_f(l28);double v43=copy_f(l29);double v44=({double v45=l30;dfinite(&float_overflow,v45,v45,v45);v45;});double v46=copy_f(l31);double v47=copy_f(l32);a4[0]=v42;a4[1]=v43;a4[2]=v44;a4[3]=v46;a4[4]=v47;live4=true;}
{int64_t v48=l0; l46=v48;live46=true;}
{int64_t lo49=INT64_C(0),hi49=copy_i(l46),step49=INT64_C(1);if(!step49)fault(c);for(int64_t counter49=lo49;counter49<hi49;++counter49){l5=counter49;live5=true;{int64_t v50=INT64_C(5);drop_i(l42); l42=v50;live42=true;}
{int64_t lo51=INT64_C(0),hi51=copy_i(l42),step51=INT64_C(1);if(!step51)fault(c);_Pragma("GCC unroll 5") for(int64_t counter51=lo51;counter51<hi51;++counter51){l6=counter51;live6=true;{int64_t v52=({ int64_t v53=copy_i(l6); int64_t v54=INT64_C(1); int64_t v55=(bounded?(v53+v54):dadd(&overflow,v53,v54)); drop_i(v53); drop_i(v54); v55; });drop_i(l40); l40=v52;live40=true;}
{int64_t v56=INT64_C(5);drop_i(l41); l41=v56;live41=true;}
{int64_t lo57=copy_i(l40),hi57=copy_i(l41),step57=INT64_C(1);if(!step57)fault(c);_Pragma("GCC unroll 4") for(int64_t counter57=lo57;counter57<hi57;++counter57){l7=counter57;live7=true;{double v58=({ double v63=({int64_t v59=copy_i(l6);double v60=a1[(bounded?v59:index_at(c,v59,5))];v60;}); double v64=({int64_t v61=copy_i(l7);double v62=a1[(bounded?v61:index_at(c,v61,5))];v62;}); double v65=v63-v64; drop_f(v63); drop_f(v64); v65; });drop_f(l8); l8=v58;live8=true;}
{double v66=({ double v71=({int64_t v67=copy_i(l6);double v68=a2[(bounded?v67:index_at(c,v67,5))];v68;}); double v72=({int64_t v69=copy_i(l7);double v70=a2[(bounded?v69:index_at(c,v69,5))];v70;}); double v73=v71-v72; drop_f(v71); drop_f(v72); v73; });drop_f(l9); l9=v66;live9=true;}
{double v74=({ double v84=({ double v81=({ double v75=copy_f(l8); double v76=copy_f(l8); double v77=v75*v76; drop_f(v75); drop_f(v76); v77; }); double v82=({ double v78=copy_f(l9); double v79=copy_f(l9); double v80=v78*v79; drop_f(v78); drop_f(v79); v80; }); double v83=v81+v82; drop_f(v81); drop_f(v82); v83; }); double v85=1.00000000000000002e-2; double v86=v84+v85; drop_f(v84); drop_f(v85); v86; });drop_f(l10); l10=v74;live10=true;}
{double v87=1.00000000000000002e-3;drop_f(l35); l35=v87;live35=true;}
{double v88=l10; l34=v88;live34=true;}
{double v89=l10; l33=v89;live33=true;}
{double v90=({ double v95=copy_f(l35); double v96=({ double v92=copy_f(l34); double v93=({ double v91=copy_f(l33); sqrt(v91); }); double v94=dfinite(&float_overflow,v92*v93,v92,v93); drop_f(v92); drop_f(v93); v94; }); double v97=v95/v96; drop_f(v95); drop_f(v96); v97; });drop_f(l11); l11=v90;live11=true;}
{int64_t v98=l6; l36=v98;live36=true;}
{double v99=({ double v106=({int64_t v101=copy_i(l36);double v102=a3[(bounded?v101:index_at(c,v101,5))];v102;}); double v107=({ double v103=copy_f(l8); double v104=copy_f(l11); double v105=v103*v104; drop_f(v103); drop_f(v104); v105; }); double v108=v106-v107; drop_f(v106); drop_f(v107); v108; });int64_t v100=copy_i(l36);a3[(bounded?v100:index_at(c,v100,5))]=v99;}
{int64_t v109=l7; l37=v109;live37=true;}
{double v110=({ double v117=({int64_t v112=copy_i(l37);double v113=a3[(bounded?v112:index_at(c,v112,5))];v113;}); double v118=({ double v114=copy_f(l8); double v115=copy_f(l11); double v116=v114*v115; drop_f(v114); drop_f(v115); v116; }); double v119=v117+v118; drop_f(v117); drop_f(v118); v119; });int64_t v111=copy_i(l37);a3[(bounded?v111:index_at(c,v111,5))]=v110;}
{int64_t v120=l6; l38=v120;live38=true;}
{double v121=({ double v128=({int64_t v123=copy_i(l38);double v124=a4[(bounded?v123:index_at(c,v123,5))];v124;}); double v129=({ double v125=copy_f(l9); double v126=copy_f(l11); double v127=v125*v126; drop_f(v125); drop_f(v126); v127; }); double v130=v128-v129; drop_f(v128); drop_f(v129); v130; });int64_t v122=copy_i(l38);a4[(bounded?v122:index_at(c,v122,5))]=v121;}
{int64_t v131=l7; l39=v131;live39=true;}
{double v132=({ double v139=({int64_t v134=copy_i(l39);double v135=a4[(bounded?v134:index_at(c,v134,5))];v135;}); double v140=({ double v136=copy_f(l9); double v137=copy_f(l11); double v138=v136*v137; drop_f(v136); drop_f(v137); v138; }); double v141=v139+v140; drop_f(v139); drop_f(v140); v141; });int64_t v133=copy_i(l39);a4[(bounded?v133:index_at(c,v133,5))]=v132;}
}}
}}
{int64_t v142=INT64_C(5);drop_i(l45); l45=v142;live45=true;}
{int64_t lo143=INT64_C(0),hi143=copy_i(l45),step143=INT64_C(1);if(!step143)fault(c);_Pragma("GCC unroll 5") for(int64_t counter143=lo143;counter143<hi143;++counter143){l6=counter143;live6=true;{int64_t v144=l6; l43=v144;live43=true;}
{double v145=({ double v154=({int64_t v147=copy_i(l43);double v148=a1[(bounded?v147:index_at(c,v147,5))];v148;}); double v155=({ double v151=1.00000000000000002e-3; double v152=({int64_t v149=copy_i(l6);double v150=a3[(bounded?v149:index_at(c,v149,5))];v150;}); double v153=v151*v152; drop_f(v151); drop_f(v152); v153; }); double v156=v154+v155; drop_f(v154); drop_f(v155); v156; });int64_t v146=copy_i(l43);a1[(bounded?v146:index_at(c,v146,5))]=v145;}
{int64_t v157=l6; l44=v157;live44=true;}
{double v158=({ double v167=({int64_t v160=copy_i(l44);double v161=a2[(bounded?v160:index_at(c,v160,5))];v161;}); double v168=({ double v164=1.00000000000000002e-3; double v165=({int64_t v162=copy_i(l6);double v163=a4[(bounded?v162:index_at(c,v162,5))];v163;}); double v166=v164*v165; drop_f(v164); drop_f(v165); v166; }); double v169=v167+v168; drop_f(v167); drop_f(v168); v169; });int64_t v159=copy_i(l44);a2[(bounded?v159:index_at(c,v159,5))]=v158;}
}}
if(__builtin_expect(overflow|float_overflow,0))fault(c);}int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);}
{double v170=0.00000000000000000e0;drop_f(l12); l12=v170;live12=true;}
{int64_t v171=INT64_C(5);drop_i(l47); l47=v171;live47=true;}
{int64_t lo172=INT64_C(0),hi172=copy_i(l47),step172=INT64_C(1);if(!step172)fault(c);_Pragma("GCC unroll 5") for(int64_t counter172=lo172;counter172<hi172;++counter172){l6=counter172;live6=true;{double v173=({ double v191=copy_f(l12); double v192=({ double v188=({ double v178=({int64_t v174=copy_i(l6);double v175=a1[(bounded?v174:index_at(c,v174,5))];v175;}); double v179=({int64_t v176=copy_i(l6);double v177=a1[(bounded?v176:index_at(c,v176,5))];v177;}); double v180=v178*v179; drop_f(v178); drop_f(v179); v180; }); double v189=({ double v185=({int64_t v181=copy_i(l6);double v182=a2[(bounded?v181:index_at(c,v181,5))];v182;}); double v186=({int64_t v183=copy_i(l6);double v184=a2[(bounded?v183:index_at(c,v183,5))];v184;}); double v187=v185*v186; drop_f(v185); drop_f(v186); v187; }); double v190=v188+v189; drop_f(v188); drop_f(v189); v190; }); double v193=v191+v192; drop_f(v191); drop_f(v192); v193; }); drop_f(l12); l12=v173;}
live12=true;
}dfinite(&float_overflow,l12,l12,l12);int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);}
{double v194=copy_f(l12);int_check(c,overflow);if(live1){for(int jj=0;jj<5;jj++)dfinite(&float_overflow,a1[jj],a1[jj],a1[jj]);}if(live2){for(int jj=0;jj<5;jj++)dfinite(&float_overflow,a2[jj],a2[jj],a2[jj]);}if(live3){for(int jj=0;jj<5;jj++)dfinite(&float_overflow,a3[jj],a3[jj],a3[jj]);}if(live4){for(int jj=0;jj<5;jj++)dfinite(&float_overflow,a4[jj],a4[jj],a4[jj]);}if(__builtin_expect(float_overflow,0))fault(c);drop_i(l0);drop_l0(l1);drop_l0(l2);drop_l0(l3);drop_l0(l4);drop_i(l5);drop_i(l6);drop_i(l7);drop_f(l8);drop_f(l9);drop_f(l10);drop_f(l11);drop_f(l12);drop_f(l13);drop_f(l14);drop_f(l15);drop_f(l16);drop_f(l17);drop_f(l18);drop_f(l19);drop_f(l20);drop_f(l21);drop_f(l22);drop_f(l23);drop_f(l24);drop_f(l25);drop_f(l26);drop_f(l27);drop_f(l28);drop_f(l29);drop_f(l30);drop_f(l31);drop_f(l32);drop_f(l35);drop_i(l40);drop_i(l41);drop_i(l42);drop_i(l45);drop_i(l47);return v194;}
if(live1){for(int jj=0;jj<5;jj++)dfinite(&float_overflow,a1[jj],a1[jj],a1[jj]);}if(live2){for(int jj=0;jj<5;jj++)dfinite(&float_overflow,a2[jj],a2[jj],a2[jj]);}if(live3){for(int jj=0;jj<5;jj++)dfinite(&float_overflow,a3[jj],a3[jj],a3[jj]);}if(live4){for(int jj=0;jj<5;jj++)dfinite(&float_overflow,a4[jj],a4[jj],a4[jj]);}
int_check(c,overflow);if(__builtin_expect(float_overflow,0))fault(c);drop_i(l0);drop_l0(l1);drop_l0(l2);drop_l0(l3);drop_l0(l4);drop_i(l5);drop_i(l6);drop_i(l7);drop_f(l8);drop_f(l9);drop_f(l10);drop_f(l11);drop_f(l12);drop_f(l13);drop_f(l14);drop_f(l15);drop_f(l16);drop_f(l17);drop_f(l18);drop_f(l19);drop_f(l20);drop_f(l21);drop_f(l22);drop_f(l23);drop_f(l24);drop_f(l25);drop_f(l26);drop_f(l27);drop_f(l28);drop_f(l29);drop_f(l30);drop_f(l31);drop_f(l32);drop_f(l35);drop_i(l40);drop_i(l41);drop_i(l42);drop_i(l45);drop_i(l47);fault(c);return (double){0};
}
static double fn0b(Context*c,uint32_t depth,int64_t l0){if(depth>1001)fault(c);
bool overflow=false;
bool float_overflow=false;
const bool bounded=true;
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
double a1[5]={0};
double a4[5]={0};
double a2[5]={0};
double a3[5]={0};
{double v0=0.00000000000000000e0;drop_f(l13); l13=v0;live13=true;}
{double v1=1.00000000000000000e0;drop_f(l14); l14=v1;live14=true;}
{double v2=({ double v3=1.00000000000000000e0; (-v3); });drop_f(l15); l15=v2;live15=true;}
{double v4=0.00000000000000000e0;drop_f(l16); l16=v4;live16=true;}
{double v5=0.00000000000000000e0;drop_f(l17); l17=v5;live17=true;}
{double v6=copy_f(l13);double v7=copy_f(l14);double v8=({double v9=l15;dfinite(&float_overflow,v9,v9,v9);v9;});double v10=copy_f(l16);double v11=copy_f(l17);a1[0]=v6;a1[1]=v7;a1[2]=v8;a1[3]=v10;a1[4]=v11;live1=true;}
{double v12=0.00000000000000000e0;drop_f(l18); l18=v12;live18=true;}
{double v13=0.00000000000000000e0;drop_f(l19); l19=v13;live19=true;}
{double v14=0.00000000000000000e0;drop_f(l20); l20=v14;live20=true;}
{double v15=1.00000000000000000e0;drop_f(l21); l21=v15;live21=true;}
{double v16=({ double v17=1.00000000000000000e0; (-v17); });drop_f(l22); l22=v16;live22=true;}
{double v18=copy_f(l18);double v19=copy_f(l19);double v20=copy_f(l20);double v21=copy_f(l21);double v22=({double v23=l22;dfinite(&float_overflow,v23,v23,v23);v23;});a2[0]=v18;a2[1]=v19;a2[2]=v20;a2[3]=v21;a2[4]=v22;live2=true;}
{double v24=0.00000000000000000e0;drop_f(l23); l23=v24;live23=true;}
{double v25=0.00000000000000000e0;drop_f(l24); l24=v25;live24=true;}
{double v26=0.00000000000000000e0;drop_f(l25); l25=v26;live25=true;}
{double v27=({ double v28=5.00000000000000000e-1; (-v28); });drop_f(l26); l26=v27;live26=true;}
{double v29=5.00000000000000000e-1;drop_f(l27); l27=v29;live27=true;}
{double v30=copy_f(l23);double v31=copy_f(l24);double v32=copy_f(l25);double v33=({double v34=l26;dfinite(&float_overflow,v34,v34,v34);v34;});double v35=copy_f(l27);a3[0]=v30;a3[1]=v31;a3[2]=v32;a3[3]=v33;a3[4]=v35;live3=true;}
{double v36=0.00000000000000000e0;drop_f(l28); l28=v36;live28=true;}
{double v37=5.00000000000000000e-1;drop_f(l29); l29=v37;live29=true;}
{double v38=({ double v39=5.00000000000000000e-1; (-v39); });drop_f(l30); l30=v38;live30=true;}
{double v40=0.00000000000000000e0;drop_f(l31); l31=v40;live31=true;}
{double v41=0.00000000000000000e0;drop_f(l32); l32=v41;live32=true;}
{double v42=copy_f(l28);double v43=copy_f(l29);double v44=({double v45=l30;dfinite(&float_overflow,v45,v45,v45);v45;});double v46=copy_f(l31);double v47=copy_f(l32);a4[0]=v42;a4[1]=v43;a4[2]=v44;a4[3]=v46;a4[4]=v47;live4=true;}
{int64_t v48=l0; l46=v48;live46=true;}
{int64_t lo49=INT64_C(0),hi49=copy_i(l46),step49=INT64_C(1);if(!step49)fault(c);for(int64_t counter49=lo49;counter49<hi49;++counter49){l5=counter49;live5=true;{int64_t v50=INT64_C(5);drop_i(l42); l42=v50;live42=true;}
{int64_t lo51=INT64_C(0),hi51=copy_i(l42),step51=INT64_C(1);if(!step51)fault(c);_Pragma("GCC unroll 5") for(int64_t counter51=lo51;counter51<hi51;++counter51){l6=counter51;live6=true;{int64_t v52=({ int64_t v53=copy_i(l6); int64_t v54=INT64_C(1); int64_t v55=(bounded?(v53+v54):dadd(&overflow,v53,v54)); drop_i(v53); drop_i(v54); v55; });drop_i(l40); l40=v52;live40=true;}
{int64_t v56=INT64_C(5);drop_i(l41); l41=v56;live41=true;}
{int64_t lo57=copy_i(l40),hi57=copy_i(l41),step57=INT64_C(1);if(!step57)fault(c);_Pragma("GCC unroll 4") for(int64_t counter57=lo57;counter57<hi57;++counter57){l7=counter57;live7=true;{double v58=({ double v63=({int64_t v59=copy_i(l6);double v60=a1[(bounded?v59:index_at(c,v59,5))];v60;}); double v64=({int64_t v61=copy_i(l7);double v62=a1[(bounded?v61:index_at(c,v61,5))];v62;}); double v65=v63-v64; drop_f(v63); drop_f(v64); v65; });drop_f(l8); l8=v58;live8=true;}
{double v66=({ double v71=({int64_t v67=copy_i(l6);double v68=a2[(bounded?v67:index_at(c,v67,5))];v68;}); double v72=({int64_t v69=copy_i(l7);double v70=a2[(bounded?v69:index_at(c,v69,5))];v70;}); double v73=v71-v72; drop_f(v71); drop_f(v72); v73; });drop_f(l9); l9=v66;live9=true;}
{double v74=({ double v84=({ double v81=({ double v75=copy_f(l8); double v76=copy_f(l8); double v77=v75*v76; drop_f(v75); drop_f(v76); v77; }); double v82=({ double v78=copy_f(l9); double v79=copy_f(l9); double v80=v78*v79; drop_f(v78); drop_f(v79); v80; }); double v83=v81+v82; drop_f(v81); drop_f(v82); v83; }); double v85=1.00000000000000002e-2; double v86=v84+v85; drop_f(v84); drop_f(v85); v86; });drop_f(l10); l10=v74;live10=true;}
{double v87=1.00000000000000002e-3;drop_f(l35); l35=v87;live35=true;}
{double v88=l10; l34=v88;live34=true;}
{double v89=l10; l33=v89;live33=true;}
{double v90=({ double v95=copy_f(l35); double v96=({ double v92=copy_f(l34); double v93=({ double v91=copy_f(l33); sqrt(v91); }); double v94=dfinite(&float_overflow,v92*v93,v92,v93); drop_f(v92); drop_f(v93); v94; }); double v97=v95/v96; drop_f(v95); drop_f(v96); v97; });drop_f(l11); l11=v90;live11=true;}
{int64_t v98=l6; l36=v98;live36=true;}
{double v99=({ double v106=({int64_t v101=copy_i(l36);double v102=a3[(bounded?v101:index_at(c,v101,5))];v102;}); double v107=({ double v103=copy_f(l8); double v104=copy_f(l11); double v105=v103*v104; drop_f(v103); drop_f(v104); v105; }); double v108=v106-v107; drop_f(v106); drop_f(v107); v108; });int64_t v100=copy_i(l36);a3[(bounded?v100:index_at(c,v100,5))]=v99;}
{int64_t v109=l7; l37=v109;live37=true;}
{double v110=({ double v117=({int64_t v112=copy_i(l37);double v113=a3[(bounded?v112:index_at(c,v112,5))];v113;}); double v118=({ double v114=copy_f(l8); double v115=copy_f(l11); double v116=v114*v115; drop_f(v114); drop_f(v115); v116; }); double v119=v117+v118; drop_f(v117); drop_f(v118); v119; });int64_t v111=copy_i(l37);a3[(bounded?v111:index_at(c,v111,5))]=v110;}
{int64_t v120=l6; l38=v120;live38=true;}
{double v121=({ double v128=({int64_t v123=copy_i(l38);double v124=a4[(bounded?v123:index_at(c,v123,5))];v124;}); double v129=({ double v125=copy_f(l9); double v126=copy_f(l11); double v127=v125*v126; drop_f(v125); drop_f(v126); v127; }); double v130=v128-v129; drop_f(v128); drop_f(v129); v130; });int64_t v122=copy_i(l38);a4[(bounded?v122:index_at(c,v122,5))]=v121;}
{int64_t v131=l7; l39=v131;live39=true;}
{double v132=({ double v139=({int64_t v134=copy_i(l39);double v135=a4[(bounded?v134:index_at(c,v134,5))];v135;}); double v140=({ double v136=copy_f(l9); double v137=copy_f(l11); double v138=v136*v137; drop_f(v136); drop_f(v137); v138; }); double v141=v139+v140; drop_f(v139); drop_f(v140); v141; });int64_t v133=copy_i(l39);a4[(bounded?v133:index_at(c,v133,5))]=v132;}
}}
}}
{int64_t v142=INT64_C(5);drop_i(l45); l45=v142;live45=true;}
{int64_t lo143=INT64_C(0),hi143=copy_i(l45),step143=INT64_C(1);if(!step143)fault(c);_Pragma("GCC unroll 5") for(int64_t counter143=lo143;counter143<hi143;++counter143){l6=counter143;live6=true;{int64_t v144=l6; l43=v144;live43=true;}
{double v145=({ double v154=({int64_t v147=copy_i(l43);double v148=a1[(bounded?v147:index_at(c,v147,5))];v148;}); double v155=({ double v151=1.00000000000000002e-3; double v152=({int64_t v149=copy_i(l6);double v150=a3[(bounded?v149:index_at(c,v149,5))];v150;}); double v153=v151*v152; drop_f(v151); drop_f(v152); v153; }); double v156=v154+v155; drop_f(v154); drop_f(v155); v156; });int64_t v146=copy_i(l43);a1[(bounded?v146:index_at(c,v146,5))]=v145;}
{int64_t v157=l6; l44=v157;live44=true;}
{double v158=({ double v167=({int64_t v160=copy_i(l44);double v161=a2[(bounded?v160:index_at(c,v160,5))];v161;}); double v168=({ double v164=1.00000000000000002e-3; double v165=({int64_t v162=copy_i(l6);double v163=a4[(bounded?v162:index_at(c,v162,5))];v163;}); double v166=v164*v165; drop_f(v164); drop_f(v165); v166; }); double v169=v167+v168; drop_f(v167); drop_f(v168); v169; });int64_t v159=copy_i(l44);a2[(bounded?v159:index_at(c,v159,5))]=v158;}
}}
if(__builtin_expect(overflow|float_overflow,0))fault(c);}int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);}
{double v170=0.00000000000000000e0;drop_f(l12); l12=v170;live12=true;}
{int64_t v171=INT64_C(5);drop_i(l47); l47=v171;live47=true;}
{int64_t lo172=INT64_C(0),hi172=copy_i(l47),step172=INT64_C(1);if(!step172)fault(c);_Pragma("GCC unroll 5") for(int64_t counter172=lo172;counter172<hi172;++counter172){l6=counter172;live6=true;{double v173=({ double v191=copy_f(l12); double v192=({ double v188=({ double v178=({int64_t v174=copy_i(l6);double v175=a1[(bounded?v174:index_at(c,v174,5))];v175;}); double v179=({int64_t v176=copy_i(l6);double v177=a1[(bounded?v176:index_at(c,v176,5))];v177;}); double v180=v178*v179; drop_f(v178); drop_f(v179); v180; }); double v189=({ double v185=({int64_t v181=copy_i(l6);double v182=a2[(bounded?v181:index_at(c,v181,5))];v182;}); double v186=({int64_t v183=copy_i(l6);double v184=a2[(bounded?v183:index_at(c,v183,5))];v184;}); double v187=v185*v186; drop_f(v185); drop_f(v186); v187; }); double v190=v188+v189; drop_f(v188); drop_f(v189); v190; }); double v193=v191+v192; drop_f(v191); drop_f(v192); v193; }); drop_f(l12); l12=v173;}
live12=true;
}dfinite(&float_overflow,l12,l12,l12);int_check(c,overflow);c->float_fault|=float_overflow;float_check(c);}
{double v194=copy_f(l12);int_check(c,overflow);if(live1){for(int jj=0;jj<5;jj++)dfinite(&float_overflow,a1[jj],a1[jj],a1[jj]);}if(live2){for(int jj=0;jj<5;jj++)dfinite(&float_overflow,a2[jj],a2[jj],a2[jj]);}if(live3){for(int jj=0;jj<5;jj++)dfinite(&float_overflow,a3[jj],a3[jj],a3[jj]);}if(live4){for(int jj=0;jj<5;jj++)dfinite(&float_overflow,a4[jj],a4[jj],a4[jj]);}if(__builtin_expect(float_overflow,0))fault(c);drop_i(l0);drop_l0(l1);drop_l0(l2);drop_l0(l3);drop_l0(l4);drop_i(l5);drop_i(l6);drop_i(l7);drop_f(l8);drop_f(l9);drop_f(l10);drop_f(l11);drop_f(l12);drop_f(l13);drop_f(l14);drop_f(l15);drop_f(l16);drop_f(l17);drop_f(l18);drop_f(l19);drop_f(l20);drop_f(l21);drop_f(l22);drop_f(l23);drop_f(l24);drop_f(l25);drop_f(l26);drop_f(l27);drop_f(l28);drop_f(l29);drop_f(l30);drop_f(l31);drop_f(l32);drop_f(l35);drop_i(l40);drop_i(l41);drop_i(l42);drop_i(l45);drop_i(l47);return v194;}
if(live1){for(int jj=0;jj<5;jj++)dfinite(&float_overflow,a1[jj],a1[jj],a1[jj]);}if(live2){for(int jj=0;jj<5;jj++)dfinite(&float_overflow,a2[jj],a2[jj],a2[jj]);}if(live3){for(int jj=0;jj<5;jj++)dfinite(&float_overflow,a3[jj],a3[jj],a3[jj]);}if(live4){for(int jj=0;jj<5;jj++)dfinite(&float_overflow,a4[jj],a4[jj],a4[jj]);}
int_check(c,overflow);if(__builtin_expect(float_overflow,0))fault(c);drop_i(l0);drop_l0(l1);drop_l0(l2);drop_l0(l3);drop_l0(l4);drop_i(l5);drop_i(l6);drop_i(l7);drop_f(l8);drop_f(l9);drop_f(l10);drop_f(l11);drop_f(l12);drop_f(l13);drop_f(l14);drop_f(l15);drop_f(l16);drop_f(l17);drop_f(l18);drop_f(l19);drop_f(l20);drop_f(l21);drop_f(l22);drop_f(l23);drop_f(l24);drop_f(l25);drop_f(l26);drop_f(l27);drop_f(l28);drop_f(l29);drop_f(l30);drop_f(l31);drop_f(l32);drop_f(l35);drop_i(l40);drop_i(l41);drop_i(l42);drop_i(l45);drop_i(l47);fault(c);return (double){0};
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
{double v1=({int64_t v2=copy_i(l0);(bounded?fn0b(c,depth+1,v2):fn0(c,depth+1,v2));});drop_f(l1); l1=v1;live1=true;}
{void* v3=({void* v4=ptl_aot_string("",0);void* v5=({double v6=copy_f(l1);void* v7=ptl_aot_string(".9f",3);int64_t v8=INT64_C(0);int_check(c,overflow);float_check(c);uint64_t v9=ptl_aot_host(c->rt,0,(uint64_t[]){bits(v6),(uint64_t)(uintptr_t)(v7),(uint64_t)(v8)}); check(c);drop_f(v6);drop_h(v7);drop_i(v8);(void*)((&v9)[0]);});int_check(c,overflow);float_check(c);uint64_t v10=ptl_aot_host(c->rt,1,(uint64_t[]){(uint64_t)(uintptr_t)(v4),(uint64_t)(uintptr_t)(v5)}); check(c);drop_h(v4);drop_h(v5);(void*)((&v10)[0]);});drop_h(l2); l2=v3;live2=true;}
{void* v11=l2; l3=v11;live3=true;}
({void* v12=copy_h(l3);int_check(c,overflow);float_check(c);uint64_t v13=ptl_aot_host(c->rt,2,(uint64_t[]){(uint64_t)(uintptr_t)(v12)}); check(c);drop_h(v12);(void)0;});
int_check(c,overflow);drop_i(l0);drop_f(l1);drop_h(l2);return;

int_check(c,overflow);drop_i(l0);drop_f(l1);drop_h(l2);return;
}
static int dispatch(void*rt,uint32_t id,const uint64_t *restrict args,uint64_t *restrict result,uint32_t depth){if(!rt){switch(id){case 1:return 0;
case 0:return 0;
default:return 2;}}Context context={.rt=rt,.depth=depth};Context*c=&context;if(setjmp(c->trap))return 1;switch(id){
case 0:{
double ret=fn0(c,depth+1,(int64_t)(args[0]));
result[0]=bits(ret);
float_check(c);return 0;}
case 1:{
fn1(c,depth+1);
float_check(c);return 0;}
default:return 2;}}
int main(void){return ptl_aot_run("fn work(steps: int) -> float\012    var x = [0.0, 1.0, -1.0, 0.0, 0.0]\012    var y = [0.0, 0.0, 0.0, 1.0, -1.0]\012    var vx = [0.0, 0.0, 0.0, -0.5, 0.5]\012    var vy = [0.0, 0.5, -0.5, 0.0, 0.0]\012    for k in range(steps)\012        for i in range(5)\012            for j in range(i + 1, 5)\012                let dx = x[i] - x[j]\012                let dy = y[i] - y[j]\012                let d2 = dx * dx + dy * dy + 0.01\012                let mag = 0.001 / (d2 * math.sqrt(d2))\012                vx[i] -= dx * mag\012                vx[j] += dx * mag\012                vy[i] -= dy * mag\012                vy[j] += dy * mag\012            end\012        end\012        for i in range(5)\012            x[i] += 0.001 * vx[i]\012            y[i] += 0.001 * vy[i]\012        end\012    end\012    var energy = 0.0\012    for i in range(5)\012        energy += x[i] * x[i] + y[i] * y[i]\012    end\012    return energy\012end\012print(f\"{work(20000):.9f}\")\012", 878, "/root/PotatoLang/bench/native/nbody.ptl", dispatch, (const unsigned char*)"\001\000\000\000\001\000\000\000\000\000\000\000\000\003\000\000\000\006\000\000\000\146\157\162\155\141\164\003\000\000\000\001\000\000\000\000\006\000\000\000\000\000\000\000\000\000\001\006\000\000\000\000\010\000\000\000\142\151\156\141\162\171\056\053\002\000\000\000\006\000\000\000\000\006\000\000\000\000\001\006\000\000\000\000\005\000\000\000\160\162\151\156\164\001\000\000\000\006\000\000\000\000\000", 103, 1);}
