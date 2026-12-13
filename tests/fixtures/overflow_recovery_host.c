#include <stdint.h>
#include <inttypes.h>
#include <stdio.h>
extern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);
int main(void) {
    const int64_t edge[] = {INT64_MIN,INT64_MIN+1,-3037000500LL,-3037000499LL,-2,-1,0,1,2,3037000499LL,3037000500LL,INT64_MAX-1,INT64_MAX};
    const int64_t sentinel[] = {INT64_MIN,73,INT64_MAX};
    unsigned n[4] = {0};
    for (unsigned i=0;i<13;i++) for (unsigned j=0;j<13;j++)
    for (unsigned k=0;k<13;k++) for (unsigned p=0;p<3;p++) {
        const int64_t a=edge[i],b=edge[j],d=edge[k],prior=sentinel[p];
        const __int128 product=(__int128)a*b;
        int64_t out=prior,expected=prior;
        int32_t status=0;
        unsigned route=0;
        if (product<INT64_MIN || product>INT64_MAX) {expected=73;route=1;}
        else if (!d) {status=2;route=2;}
        else {
            const __int128 q=product/d;
            if (q<INT64_MIN || q>INT64_MAX) {expected=73;route=3;}
            else expected=(int64_t)q;
        }
        const int32_t actual=oreslang_scalar_entry(a,b,d,0,&out);
        if (actual!=status || out!=expected) {
            fprintf(stderr,"mismatch %" PRId64 ",%" PRId64 ",%" PRId64 " status=%d expected=%d\n",a,b,d,actual,status);
            return 1;
        }
        n[route]++;
    }
    printf("RECOVERY_ORACLE_PASS normal=%u mul_catch=%u propagated=%u div_catch=%u\n",n[0],n[1],n[2],n[3]);
    return 0;
}
