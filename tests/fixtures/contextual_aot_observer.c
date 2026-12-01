#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>

extern int32_t oreslang_scalar_entry(int64_t, int64_t, int64_t, int64_t, int64_t *);
static volatile unsigned active;
static volatile uint64_t counts[5];
void *__real_malloc(size_t);
void *__real_calloc(size_t, size_t);
void *__real_realloc(void *, size_t);
void *__real_aligned_alloc(size_t, size_t);
void __real_free(void *);
void *__wrap_malloc(size_t n) { if (active) ++counts[0]; return __real_malloc(n); }
void *__wrap_calloc(size_t a, size_t b) { if (active) ++counts[1]; return __real_calloc(a,b); }
void *__wrap_realloc(void *p, size_t n) { if (active) ++counts[2]; return __real_realloc(p,n); }
void *__wrap_aligned_alloc(size_t a, size_t n) { if (active) ++counts[3]; return __real_aligned_alloc(a,n); }
void __wrap_free(void *p) { if (active) ++counts[4]; __real_free(p); }
#ifndef CALLS
#define CALLS 100000
#endif
#ifndef CONTROL_HOOK
#define CONTROL_HOOK 0
#endif
int main(void) {
    for (int i=0; i<CALLS; ++i) {
        int64_t out=17;
        active=1;
        int32_t status=oreslang_scalar_entry(0,0,0,0,&out);
        active=0;
        if (status!=STATUS || out!=EXPECTED) return 76;
    }
    if (CONTROL_HOOK) {
        for (int i=0; i<5; ++i)
            if (counts[i] != (uint64_t)(i+1==CONTROL_HOOK)) return 78;
        return 77;
    }
    for (int i=0; i<5; ++i) if (counts[i]) return 77;
    printf("CONTEXTUAL_AOT_OBSERVED calls=%d status=%d\n", CALLS, STATUS);
    return 0;
}
