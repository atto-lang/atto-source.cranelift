/* Standalone x86 SSE2 reference. Not Atto compiler output. */
#include <emmintrin.h>
#include <stdint.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <limits.h>
static uint64_t checks;
static void require(int ok) { ++checks; if (!ok) { fprintf(stderr,"FAIL check=%" PRIu64 "\n", checks); exit(1); } }
static int64_t widen_pair(int32_t v) {
#ifdef MUTANT_NAIVE_SIGN_EXTEND
    return (int64_t)v;
#else
    return v == INT32_MIN ? INT64_C(2147483648) : (int64_t)v;
#endif
}
static int64_t check_block(const int16_t a[8], const int16_t b[8]) {
    __m128i va = _mm_loadu_si128((const __m128i_u *)a);
    __m128i vb = _mm_loadu_si128((const __m128i_u *)b);
    int32_t lane[4];
    _mm_storeu_si128((__m128i_u *)lane, _mm_madd_epi16(va,vb));
    int64_t actual=0, expected=0;
    for (unsigned k=0;k<4;k++) {
        int64_t ref=(int64_t)a[2*k]*b[2*k]+(int64_t)a[2*k+1]*b[2*k+1];
        require(widen_pair(lane[k])==ref);
        actual+=widen_pair(lane[k]); expected+=ref;
    }
    require(actual==expected);
    return actual;
}
static uint32_t rnd=0x91db0251;
static int16_t next(void) {
    rnd ^= rnd << 13; rnd ^= rnd >> 17; rnd ^= rnd << 5;
    return (int16_t)((int32_t)(rnd & 65535)-32768);
}
int main(void) {
    const int16_t ends[]={-32768,-32767,-1,0,1,32766,32767};
    int16_t a[8],b[8];
    for (unsigned i=0;i<7;i++) for (unsigned j=0;j<7;j++)
      for (unsigned k=0;k<7;k++) for (unsigned l=0;l<7;l++) {
        for (unsigned p=0;p<8;p+=2) { a[p]=ends[i];b[p]=ends[j];a[p+1]=ends[k];b[p+1]=ends[l]; }
        (void)check_block(a,b);
      }
    for(unsigned q=0;q<65536;q++) {
        for(unsigned i=0;i<8;i++){a[i]=next();b[i]=next();}
        if(q%16==0){a[0]=a[1]=b[0]=b[1]=-32768;}
        (void)check_block(a,b);
    }
    for(unsigned mode=0;mode<3;mode++) {
        int64_t sum=0,ref=0;
        for(unsigned q=0;q<8192;q++) {
            for(unsigned i=0;i<8;i++) {
                a[i]=-32768; b[i]=mode==0?-32768:mode==1?32767:(i%2?-32768:32767);
                ref+=(int64_t)a[i]*b[i];
            }
            sum+=check_block(a,b); require(sum==ref);
        }
        const int64_t gold[]={INT64_C(70368744177664),-INT64_C(70366596694016),INT64_C(1073741824)};
        require(sum==gold[mode]);
    }
    printf("SIMD_REFERENCE_PASS checks=%" PRIu64 "\n", checks);
    return 0;
}
