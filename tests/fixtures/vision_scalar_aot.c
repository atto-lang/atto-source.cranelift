#include <stdint.h>
#include <stdio.h>
#include <assert.h>
extern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);
int main(void) {
    const int64_t v[] = {INT64_MIN,-1,0,1,2,50,100,101,4194304,4194305,2147483647,2147483648LL,INT64_MAX};
    unsigned count=0;
    for(unsigned a=0;a<13;a++) for(unsigned b=0;b<13;b++) for(unsigned i=0;i<13;i++) {
#ifdef BUDGET
        int64_t u=v[a],n=v[b],cap=v[i],out=-7;
        int expected=cap>0 && cap<=2147483647 && u>=0 && n>0 && (__int128)u+n<=cap;
        assert(oreslang_scalar_entry(u,n,cap,0,&out)==0 && out==expected);
        count++;
#else
        for(unsigned t=0;t<13;t++) {
            int64_t x=v[a],y=v[b],z=v[i],threshold=v[t],out=-7;
            int expected=x>0 && x<=4194304 && y>0 && y<=4194304 && z>=0 && z<=x && z<=y && threshold>=0 && threshold<=100 && (__int128)z*100>((__int128)x+y-z)*threshold;
            assert(oreslang_scalar_entry(x,y,z,threshold,&out)==0 && out==expected);
            count++;
        }
#endif
    }
#ifdef BUDGET
    printf("VISION_BUDGET_PASS %u\n",count);
#else
    printf("VISION_NMS_PASS %u\n",count);
#endif
}
