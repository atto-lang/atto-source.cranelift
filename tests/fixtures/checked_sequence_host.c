/* Host oracle for generated linked scalar guests: (a*b)/c. */
#include <stdint.h>
#include <inttypes.h>
#include <stdio.h>
extern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);
int main(void) {
    const int64_t edges[] = {INT64_MIN, INT64_MIN+1, -3037000500LL, -3037000499LL,
        -2, -1, 0, 1, 2, 3037000499LL, 3037000500LL, INT64_MAX-1, INT64_MAX};
    const int64_t sentinels[] = {INT64_MIN, 73, INT64_MAX};
    unsigned counts[4] = {0};
    for (unsigned i=0;i<13;i++) for (unsigned j=0;j<13;j++)
    for (unsigned k=0;k<13;k++) for (unsigned p=0;p<3;p++) {
        const int64_t a=edges[i], b=edges[j], c=edges[k], prior=sentinels[p];
        const __int128 product=(__int128)a*b;
        int64_t expected=prior, out=prior;
        int32_t status=0;
        unsigned route=0;
        if (product<INT64_MIN || product>INT64_MAX) { status=1; route=1; }
        else if (c==0) { status=2; route=2; }
        else {
            const __int128 quotient=product/c;
            if (quotient<INT64_MIN || quotient>INT64_MAX) { status=1; route=3; }
            else expected=(int64_t)quotient;
        }
        const int32_t actual=oreslang_scalar_entry(a,b,c,0,&out);
        if (actual!=status || out!=expected) {
            fprintf(stderr,"mismatch a=%" PRId64 " b=%" PRId64 " c=%" PRId64 " status=%d expected=%d\n",a,b,c,actual,status);
            return 1;
        }
        counts[route]++;
    }
    printf("CHECKED_SEQUENCE_OK normal=%u mul_overflow=%u divide_zero=%u div_overflow=%u\n",counts[0],counts[1],counts[2],counts[3]);
    return 0;
}
