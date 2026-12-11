/* HOST oracle for actual Cranelift linked scalar guest. */
#include <stdint.h>
#include <stdio.h>
#include <inttypes.h>
extern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);
int main(void) {
    const int64_t edges[] = {INT64_MIN, INT64_MIN+1, -3037000500LL, -3037000499LL,
        -2, -1, 0, 1, 2, 3037000499LL, 3037000500LL, INT64_MAX-1, INT64_MAX};
    unsigned values=0, overflows=0;
    for (unsigned i=0; i<sizeof(edges)/sizeof(edges[0]); ++i) {
        for (unsigned j=0; j<sizeof(edges)/sizeof(edges[0]); ++j) {
            const int64_t a=edges[i], b=edges[j];
            int64_t expected=0;
            const int overflow=__builtin_mul_overflow(a,b,&expected);
            int64_t out=INT64_C(0x123456789abcdef);
            const int32_t status=oreslang_scalar_entry(a,b,0,0,&out);
            if (overflow) {
                if (status!=1 || out!=INT64_C(0x123456789abcdef)) {
                    fprintf(stderr,"overflow mismatch: %" PRId64 ",%" PRId64 "\n",a,b); return 1;
                }
                ++overflows;
            } else {
                if (status!=0 || out!=expected) {
                    fprintf(stderr,"value mismatch: %" PRId64 ",%" PRId64 "\n",a,b); return 1;
                }
                ++values;
            }
        }
    }
    if (values!=99 || overflows!=70) return 2;
    printf("DYNAMIC_MUL_NATIVE_ORACLE_OK values=%u overflows=%u\n",values,overflows);
    return 0;
}
