#include <stdint.h>
int32_t oreslang_scalar_entry(int64_t a,int64_t b,int64_t d,int64_t ignored,int64_t *out) {
    (void)ignored;
    int64_t p;
#ifdef EAGER
    if (!d) return 2;
#endif
    if (__builtin_mul_overflow(a,b,&p) || (p==INT64_MIN && d==-1)) {
#ifdef WRONG_FALLBACK
        *out=99;
#else
        *out=73;
#endif
        return 0;
    }
    if (!d) {
#ifdef CATCH_ALL
        *out=73; return 0;
#elif defined(WRITE_FAIL)
        *out=0;
#endif
        return 2;
    }
    *out=p/d;
    return 0;
}
