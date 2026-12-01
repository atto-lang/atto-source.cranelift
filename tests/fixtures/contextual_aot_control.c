#include <stdint.h>
#include <stdlib.h>
static void *volatile sink;
int32_t oreslang_scalar_entry(int64_t a, int64_t b, int64_t c, int64_t d, int64_t *out) {
    (void)a; (void)b; (void)c; (void)d;
    switch (CONTROL_HOOK) {
        case 1: sink=malloc(16); break;
        case 2: sink=calloc(1,16); break;
        case 3: sink=realloc(NULL,16); break;
        case 4: sink=aligned_alloc(16,16); break;
        case 5: free(NULL); break;
        default: break;
    }
    *out=42;
    return 0;
}
