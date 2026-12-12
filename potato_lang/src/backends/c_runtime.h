/* Yukon checked scalar and ownership ABI. GCC's optimizer sees the numeric helpers. */
#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>
#include <math.h>
#include <float.h>
#include <limits.h>
#include <string.h>
#include <stdlib.h>
#include <setjmp.h>
#ifdef __AVX2__
#include <immintrin.h>
#endif
typedef struct List { int64_t rc,len,cap; const void *info; } List;
typedef struct Tensor { int64_t rc; uint32_t dtype,rank; void *data; const int64_t *shape,*strides; void *drop,*owner; } Tensor;
typedef struct Context { void *rt; jmp_buf trap; uint32_t depth; bool float_fault; } Context;
extern int ptl_aot_run(const char*,size_t,const char*,int(*)(void*,uint32_t,const uint64_t*,uint64_t*,uint32_t),const unsigned char*,size_t,uint32_t);
extern uint64_t ptl_aot_host(void*,uint32_t,const uint64_t*);
extern bool ptl_aot_failed(void*);
extern void ptl_aot_guard(void*,uint32_t,const uint64_t*);
extern List *ptl_aot_list_new(void*,uint32_t,int64_t) __attribute__((malloc));
extern List *ptl_aot_list_new_uninit(void*,uint32_t,int64_t) __attribute__((malloc));
extern List *ptl_aot_unique(void*,List*,bool);
extern void ptl_aot_list_drop(List*);
extern void ptl_aot_handle_retain(void*),ptl_aot_handle_drop(void*),ptl_aot_tensor_drop(Tensor*);
extern void *ptl_aot_string(const char*,size_t);
extern double ptl_aot_truediv(int64_t,int64_t),ptl_aot_pow(void*,double,double);
extern double ptl_aot_hypot(double,double),ptl_aot_float_special(void*,double,double,bool);
extern int ptl_aot_cmp(int64_t,double);
static inline __attribute__((noreturn, cold)) void fault(Context *c) { longjmp(c->trap,1); }
static inline void check(Context *c) { if (__builtin_expect(ptl_aot_failed(c->rt),0)) fault(c); }
static inline uint64_t bits(double x) { uint64_t r; memcpy(&r,&x,8); return r; }
static inline double number(uint64_t x) { double r; memcpy(&r,&x,8); return r; }
static inline int64_t add(Context*c,int64_t a,int64_t b) { int64_t r; if(__builtin_expect(__builtin_add_overflow(a,b,&r),0)) fault(c); return r; }
static inline int64_t sub(Context*c,int64_t a,int64_t b) { int64_t r; if(__builtin_expect(__builtin_sub_overflow(a,b,&r),0)) fault(c); return r; }
static inline int64_t mul(Context*c,int64_t a,int64_t b) { int64_t r; if(__builtin_expect(__builtin_mul_overflow(a,b,&r),0)) fault(c); return r; }
static inline int64_t neg(Context*c,int64_t a) { return sub(c,0,a); }
/* Overflow results are defined modulo 2^64 by GCC's builtins, never signed UB. */
static inline int64_t dadd(bool *bad,int64_t a,int64_t b) { int64_t r; *bad|=__builtin_add_overflow(a,b,&r); return r; }
static inline int64_t dsub(bool *bad,int64_t a,int64_t b) { int64_t r; *bad|=__builtin_sub_overflow(a,b,&r); return r; }
static inline int64_t dmul(bool *bad,int64_t a,int64_t b) { int64_t r; *bad|=__builtin_mul_overflow(a,b,&r); return r; }
static inline void int_check(Context*c,bool bad) { if(__builtin_expect(bad,0)) fault(c); }
static inline void float_check(Context*c) { if(__builtin_expect(c->float_fault,0)) fault(c); }
/* Unlike hardware fenv flags, this obligation survives GCC folding, dead-value
   elimination and scheduling. Closed finite-input graphs use branchless flags;
   graphs with explicit nonfinite inputs/unknown imports keep ptl_finite.
   `!(fabs(r) <= DBL_MAX)` is IEEE-754 equivalent to `!isfinite(r)` and vectorizes cleanly. */
static inline double dfinite(bool*bad,double r,double a,double b) { (void)a; (void)b; *bad|=!(fabs(r)<=DBL_MAX); return r; }
static inline int64_t idiv(Context*c,int64_t a,int64_t b) { if(__builtin_expect(b==0 || (a==INT64_MIN && b==-1),0)) fault(c); int64_t q=a/b,r=a%b; return q-((r!=0)&&((r<0)!=(b<0))); }
static inline int64_t imod(Context*c,int64_t a,int64_t b) { if(__builtin_expect(b==0 || (a==INT64_MIN && b==-1),0)) fault(c); int64_t r=a%b; return r!=0 && ((r<0)!=(b<0)) ? r+b:r; }
static inline int64_t ipow(Context*c,int64_t a,int64_t b) { if(__builtin_expect(b<0,0)) fault(c); int64_t r=1; while(b) { if(b&1) r=mul(c,r,a); b>>=1; if(b) a=mul(c,a,a); } return r; }
static inline int64_t shl(Context*c,int64_t a,int64_t b) { if(__builtin_expect(b<0,0)) fault(c); if(__builtin_expect(b>=64,0)) { if(a) fault(c); return 0; } __int128 r=(__int128)a*(((__int128)1)<<b); if(__builtin_expect(r<INT64_MIN || r>INT64_MAX,0)) fault(c); return (int64_t)r; }
static inline int64_t shr(Context*c,int64_t a,int64_t b) { if(__builtin_expect(b<0,0)) fault(c); return __builtin_expect(b>=64,0) ? -(a<0):a>>b; }
static inline double ptl_finite(Context*c,double r,double a,double b) { if(__builtin_expect(isnan(r) || (isinf(r)&&isfinite(a)&&isfinite(b)),0)) fault(c); return r; }
static inline double fdiv(Context*c,double a,double b) { if(__builtin_expect(b==0,0)) fault(c); return ptl_finite(c,a/b,a,b); }
static inline double true_div(Context*c,int64_t a,int64_t b) { if(__builtin_expect(b==0,0)) fault(c); if(__builtin_expect(a>=-9007199254740992LL && a<=9007199254740992LL && b>=-9007199254740992LL && b<=9007199254740992LL,1)) return (double)a/(double)b; return ptl_aot_truediv(a,b); }
static inline double fmodulo(Context*c,double a,double b) { if(__builtin_expect(b==0,0)) fault(c); if(__builtin_expect(!isfinite(a)||!isfinite(b),0)) { double r=ptl_aot_float_special(c->rt,a,b,false); check(c); return r; } double r=fmod(a,b); if(r && ((r<0)!=(b<0))) r+=b; else if(!r) r=copysign(0,b); return ptl_finite(c,r,a,b); }
static inline double ffloor(Context*c,double a,double b) { if(__builtin_expect(b==0,0)) fault(c); if(__builtin_expect(!isfinite(a)||!isfinite(b),0)) { double r=ptl_aot_float_special(c->rt,a,b,true); check(c); return r; } double r=fmod(a,b),q=(a-r)/b; if(r && ((r<0)!=(b<0))) q-=1; double f=q==0 ? copysign(0,a/b):floor(q); if(q-f>0.5) f+=1; return ptl_finite(c,f,a,b); }
static inline int64_t to_int(Context*c,double a) { if(__builtin_expect(!(a>=-9223372036854775808.0 && a<9223372036854775808.0),0)) fault(c); return (int64_t)a; }
static inline int64_t index_at(Context*c,int64_t i,int64_t n) { if(__builtin_expect(i<0,0)) i+=n; if(__builtin_expect((uint64_t)i>=(uint64_t)n,0)) fault(c); return i; }
static inline int64_t index_positive(Context*c,int64_t i,int64_t n) { if(__builtin_expect((uint64_t)i>=(uint64_t)n,0)) fault(c); return i; }
static inline List *unique(Context*c,List*p,bool grow) { if(__builtin_expect(p->rc==1 && (!grow || p->len<p->cap),1)) return p; p=ptl_aot_unique(c->rt,p,grow); check(c); return p; }
static inline List *new_list(Context*c,uint32_t t,int64_t n) { List*p=ptl_aot_list_new(c->rt,t,n); check(c); p->rc=1; p->len=p->cap=n>0?n:0; return p; }
/* 8-slot scalar-list freelist cache keyed by (element type_id, capacity). */
#define PTL_LIST_CACHE_MAX_ELEMS 524288
typedef struct PtlListSlot { uint32_t ty; List *p; } PtlListSlot;
static PtlListSlot ptl_list_cache[8];
static bool ptl_list_cache_init = false;
static void ptl_list_cache_drain(void) {
    for (int i = 0; i < 8; i++) {
        if (ptl_list_cache[i].p) { ptl_aot_list_drop(ptl_list_cache[i].p); ptl_list_cache[i].p = NULL; }
    }
}
static inline List *new_scalar_list(Context *c, uint32_t t, int64_t n) {
    int64_t need = n > 0 ? n : 0;
    if (need > 0 && need <= PTL_LIST_CACHE_MAX_ELEMS) {
        for (int i = 0; i < 8; i++) {
            List *p = ptl_list_cache[i].p;
            if (p && ptl_list_cache[i].ty == t && p->cap >= need && p->cap <= need * 2) {
                ptl_list_cache[i].p = NULL;
                p->rc = 1; p->len = need;
                return p;
            }
        }
    }
    List *p = ptl_aot_list_new_uninit(c->rt, t, n); check(c); p->rc = 1; p->len = p->cap = need; return p;
}
static inline void drop_scalar_list(uint32_t t, List *v) {
    if (__builtin_expect(!v, 0)) return;
    if (v->rc > 1) { --v->rc; return; }
    if (v->cap > 0 && v->cap <= PTL_LIST_CACHE_MAX_ELEMS) {
        if (__builtin_expect(!ptl_list_cache_init, 0)) { ptl_list_cache_init = true; atexit(ptl_list_cache_drain); }
        for (int i = 0; i < 8; i++) {
            if (!ptl_list_cache[i].p) { ptl_list_cache[i].ty = t; ptl_list_cache[i].p = v; return; }
        }
        ptl_aot_list_drop(ptl_list_cache[0].p);
        ptl_list_cache[0].ty = t; ptl_list_cache[0].p = v;
        return;
    }
    ptl_aot_list_drop(v);
}
static inline void ptl_copy_scalar(void *restrict dst, const void *restrict src, int64_t n, size_t elem_sz) {
    size_t bytes = (size_t)n * elem_sz;
    if (__builtin_expect(bytes <= 128, 1)) {
        uint8_t *restrict d = (uint8_t*)dst;
        const uint8_t *restrict s = (const uint8_t*)src;
        size_t i = 0;
#ifdef __AVX2__
        for (; i + 32 <= bytes; i += 32) {
            _mm256_storeu_si256((__m256i*)(d + i), _mm256_loadu_si256((const __m256i*)(s + i)));
        }
#endif
        for (; i + 8 <= bytes; i += 8) {
            uint64_t w; memcpy(&w, s + i, 8); memcpy(d + i, &w, 8);
        }
        for (; i < bytes; i++) d[i] = s[i];
    } else {
        memcpy(dst, src, bytes);
    }
}
