/* Standalone ARM NEON reference, not Atto-generated code. */
#include <arm_neon.h>
#include <stdint.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
static uint64_t checks;
static void require(int ok,const char *label){++checks;if(!ok){fprintf(stderr,"FAIL %s check=%" PRIu64 "\n",label,checks);exit(1);}}
static int64_t block(const int16_t a[8],const int16_t b[8]){
    int16x8_t x=vld1q_s16(a),y=vld1q_s16(b);
    int32x4_t lo=vmull_s16(vget_low_s16(x),vget_low_s16(y));
    int32x4_t hi=vmull_s16(vget_high_s16(x),vget_high_s16(y));
    int64_t pair[4];
#ifdef MUTANT_NARROW
    vst1q_s64(pair,vmovl_s32(vget_low_s32(vpaddq_s32(lo,hi))));
    vst1q_s64(pair+2,vmovl_s32(vget_high_s32(vpaddq_s32(lo,hi))));
#elif defined(MUTANT_UNSIGNED)
    vst1q_s64(pair,vreinterpretq_s64_u64(vpaddlq_u32(vreinterpretq_u32_s32(lo))));
    vst1q_s64(pair+2,vreinterpretq_s64_u64(vpaddlq_u32(vreinterpretq_u32_s32(hi))));
#else
    vst1q_s64(pair,vpaddlq_s32(lo));
    vst1q_s64(pair+2,vpaddlq_s32(hi));
#endif
    int64_t actual=0,expected=0;
    for(unsigned j=0;j<4;j++){
        int64_t ref=(int64_t)a[2*j]*b[2*j]+(int64_t)a[2*j+1]*b[2*j+1];
        require(pair[j]==ref,"pair");
        actual+=pair[j];expected+=ref;
    }
    require(actual==expected,"block");
    return actual;
}
static uint32_t state=0x91db0251;
static int16_t next(void){state^=state<<13;state^=state>>17;state^=state<<5;return (int16_t)((int32_t)(state&65535)-32768);}
int main(void){
    const int16_t ends[]={-32768,-32767,-1,0,1,32766,32767};
    int16_t a[8],b[8];
    for(unsigned i=0;i<7;i++)for(unsigned j=0;j<7;j++)for(unsigned k=0;k<7;k++)for(unsigned l=0;l<7;l++){
        for(unsigned p=0;p<8;p+=2){a[p]=ends[i];b[p]=ends[j];a[p+1]=ends[k];b[p+1]=ends[l];}
        (void)block(a,b);
    }
    for(unsigned t=0;t<65536;t++){
        for(unsigned i=0;i<8;i++){a[i]=next();b[i]=next();}
        if(t%16==0){a[0]=a[1]=b[0]=b[1]=-32768;}
        (void)block(a,b);
    }
    for(unsigned mode=0;mode<3;mode++){
        int64_t sum=0,ref=0;
        for(unsigned t=0;t<8192;t++){
            for(unsigned i=0;i<8;i++){a[i]=-32768;b[i]=mode==0?-32768:mode==1?32767:i%2?-32768:32767;ref+=(int64_t)a[i]*b[i];}
            sum+=block(a,b);require(sum==ref,"prefix");
        }
        const int64_t expected[]={INT64_C(70368744177664),-INT64_C(70366596694016),INT64_C(1073741824)};
        require(sum==expected[mode],"full");
    }
    printf("NEON_REFERENCE_PASS checks=%" PRIu64 "\n",checks);
    return 0;
}
