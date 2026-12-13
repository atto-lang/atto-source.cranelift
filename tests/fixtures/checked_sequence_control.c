#include <stdint.h>
int32_t oreslang_scalar_entry(int64_t a,int64_t b,int64_t c,int64_t ignored,int64_t *out) {
    (void)ignored;
    int64_t p;
#ifdef EAGER
    if (!c) return 2;
#endif
    if (__builtin_mul_overflow(a,b,&p)) {
#ifdef WRITE_FAIL
        *out=0;
#endif
        return 1;
    }
    if (!c) return 2;
    if (p==INT64_MIN && c==-1) {
#ifdef BAD_STATUS
        return 2;
#else
        return 1;
#endif
    }
    *out=p/c;
    return 0;
}
