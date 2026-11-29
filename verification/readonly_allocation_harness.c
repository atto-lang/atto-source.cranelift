/* Linux GNU linker-wrap measurement of a closed readonly guest call window.
 * Startup, shared-library internals and unwrapped allocators are outside scope. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

extern int atto_readonly_guest(void);
static volatile unsigned active;
static volatile uint64_t allocations, releases;
extern void *__real_malloc(size_t);
extern void *__real_calloc(size_t, size_t);
extern void *__real_realloc(void *, size_t);
extern void *__real_aligned_alloc(size_t, size_t);
extern void __real_free(void *);
void *__wrap_malloc(size_t n) { if (active) ++allocations; return __real_malloc(n); }
void *__wrap_calloc(size_t n, size_t k) { if (active) ++allocations; return __real_calloc(n,k); }
void *__wrap_realloc(void *p, size_t n) { if (active) ++allocations; return __real_realloc(p,n); }
void *__wrap_aligned_alloc(size_t a, size_t n) { if (active) ++allocations; return __real_aligned_alloc(a,n); }
void __wrap_free(void *p) { if (active) ++releases; __real_free(p); }

int main(int argc, char **argv) {
    const unsigned calls = 100000;
    if (argc != 2) return 2;
    int expected = atoi(argv[1]);
    if (expected != 42 && expected != 54) return 2;
    uint64_t checksum = 0;
    active = 1;
    for (unsigned i = 0; i < calls; ++i) {
        int result = atto_readonly_guest();
        if (result != expected) { active = 0; return 4; }
        checksum += (unsigned)result;
    }
    active = 0;
    printf("READONLY_ALLOC calls=%u checksum=%llu alloc=%llu free=%llu\n", calls,
        (unsigned long long)checksum, (unsigned long long)allocations, (unsigned long long)releases);
    return allocations || releases ? 3 : 0;
}
