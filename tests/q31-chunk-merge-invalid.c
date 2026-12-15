#include <inttypes.h>
#pragma GCC diagnostic push
// Renaming main removes its special implicit-return rule. This unused function is never called.
#pragma GCC diagnostic ignored "-Wreturn-type"
#define main q31_existing_reference_main
#include "q31-chunk-merge-reference.c"
#undef main
#pragma GCC diagnostic pop

static int spec_valid(struct acc a) {
    if (a.n < 0 || a.n > MAX_COUNT || a.r < 0 || a.r >= B) return 0;
    const __int128 value = (__int128)a.h * B + a.r;
    return value >= -(__int128)(B-1)*B*a.n && value <= (__int128)B*B*a.n;
}
static void verify(int ok,const char *what,struct acc a,struct acc b){
    if(!ok){fprintf(stderr,"FAIL %s a=(%" PRId64 ",%" PRId64 ",%" PRId64 ") b=(%" PRId64 ",%" PRId64 ",%" PRId64 ")\n",what,a.h,a.r,a.n,b.h,b.r,b.n);exit(1);}
}
static void pair(struct acc a,struct acc b,uint64_t *accepted,uint64_t *denied) {
    const struct acc sentinel={INT64_MIN,INT64_MAX,-1};
    struct acc out=sentinel;
    int expected=spec_valid(a)&&spec_valid(b)&&(__int128)a.n+b.n<=MAX_COUNT;
    int ok=merge(a,b,&out);
    verify(ok==expected,"admission",a,b);
    if(!expected){verify(eq(out,sentinel),"denial changed output",a,b);(*denied)++;}
    else {verify(spec_valid(out)&&eq(out,from(exact(a)+exact(b),a.n+b.n)),"admitted result",a,b);(*accepted)++;}
    struct acc alias_a=a,alias_b=b;
    verify(merge(alias_a,b,&alias_a)==expected,"alias a admission",a,b);
    verify(merge(a,alias_b,&alias_b)==expected,"alias b admission",a,b);
    verify(eq(alias_a,expected?out:a)&&eq(alias_b,expected?out:b),"alias state",a,b);
}
int main(void){
    const int64_t ns[]={INT64_MIN,-65536,-1,0,1,2,32768,65535,65536,65537,INT64_MAX};
    const int64_t rs[]={INT64_MIN,-B,-1,0,1,B/2,B-2,B-1,B,B+1,INT64_MAX};
    struct acc corpus[2000];size_t len=0;uint64_t valid_count=0,accept=0,deny=0;
    for(size_t i=0;i<sizeof(ns)/sizeof(*ns);++i){
        int64_t n=ns[i],safe_n=n>=0&&n<=MAX_COUNT?n:1;
        int64_t lo=-(B-1)*safe_n,hi=B*safe_n;
        const int64_t hs[]={INT64_MIN,lo-1,lo,lo+1,-B,-1,0,1,B,hi-1,hi,hi+1,INT64_MAX};
        for(size_t j=0;j<sizeof(hs)/sizeof(*hs);++j)for(size_t k=0;k<sizeof(rs)/sizeof(*rs);++k){
            struct acc a={hs[j],rs[k],n};require(len<sizeof(corpus)/sizeof(*corpus));corpus[len++]=a;
            verify(valid(a)==spec_valid(a),"state validity",a,(struct acc){0,0,0});valid_count+=spec_valid(a);
        }
    }
    for(size_t i=0;i<len;++i)for(size_t j=0;j<len;++j)pair(corpus[i],corpus[j],&accept,&deny);
    printf("Q31_INVALID_STATE_PASS states=%zu valid=%" PRIu64 " pairs=%zu admitted=%" PRIu64 " denied=%" PRIu64 " alias_checks=%zu\n",len,valid_count,len*len,accept,deny,2*len*len);
    return 0;
}
