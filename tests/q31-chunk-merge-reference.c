#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <limits.h>
#define B INT64_C(2147483648)
#define MAX_COUNT 65536
struct acc { int64_t h,r,n; };
static int valid(struct acc a) {
    if(a.n<0 || a.n>MAX_COUNT || a.r<0 || a.r>=B) return 0;
    int64_t lo=-(B-1)*a.n,hi=B*a.n;
    return a.h>=lo && a.h<=hi && (a.h<hi || a.r==0);
}
static int merge(struct acc a,struct acc b,struct acc *out) {
    if(!valid(a)||!valid(b)||a.n>MAX_COUNT-b.n) return 0;
    int64_t r=a.r+b.r,carry=r>=B;
    *out=(struct acc){a.h+b.h+carry,r-carry*B,a.n+b.n};
    return 1;
}
static __int128 exact(struct acc a){return (__int128)a.h*B+a.r;}
static struct acc from(__int128 x,int64_t n){int64_t h=(int64_t)(x/B),r=(int64_t)(x%B);if(r<0){--h;r+=B;}return (struct acc){h,r,n};}
static void require(int yes){if(!yes){fputs("FAIL\n",stderr);exit(1);}}
static int eq(struct acc a,struct acc b){return a.h==b.h&&a.r==b.r&&a.n==b.n;}
static int32_t finish(struct acc a){int64_t q=a.h+(a.h<0&&a.r>0);return q>=B?INT32_MAX:q< -B?INT32_MIN:(int32_t)q;}
static int32_t reference(__int128 x){x/=B;return x>=B?INT32_MAX:x< -B?INT32_MIN:(int32_t)x;}
static uint64_t rng=UINT64_C(0x123456789abcdef0);
static uint64_t next(void){rng^=rng<<13;rng^=rng>>7;rng^=rng<<17;return rng;}
static struct acc random_acc(int64_t n){if(!n)return (struct acc){0,0,0};int64_t h=(int64_t)(next()%(uint64_t)((2*B-1)*n+1))-(B-1)*n;return (struct acc){h,h==B*n?0:(int64_t)(next()%(uint64_t)B),n};}
int main(void){uint64_t triples=0,denials=0;struct acc v[180];size_t len=0;const int64_t ns[]={0,1,2,32768,65535,65536};const int64_t low[]={0,1,B/2,B-2,B-1};
 for(size_t i=0;i<sizeof(ns)/sizeof(*ns);i++){int64_t n=ns[i],lo=-(B-1)*n,hi=B*n;int64_t hs[]={lo,lo+1,-1,0,1,hi-1,hi};for(size_t j=0;j<7;j++)for(size_t k=0;k<5;k++){struct acc a={hs[j],low[k],n};if(valid(a)){require(len<180);v[len++]=a;}}}
 for(size_t i=0;i<len;i++)for(size_t j=0;j<len;j++){struct acc a=v[i],b=v[j],out={123,456,789};int ok=merge(a,b,&out);if(a.n+b.n>MAX_COUNT){require(!ok&&eq(out,(struct acc){123,456,789}));denials++;continue;}require(ok&&valid(out)&&eq(out,from(exact(a)+exact(b),a.n+b.n))&&finish(out)==reference(exact(a)+exact(b)));}
 for(int i=0;i<250000;i++){int64_t n=(int64_t)(next()%65537),m=(int64_t)(next()%(uint64_t)(65537-n)),p=(int64_t)(next()%(uint64_t)(65537-n-m));struct acc a=random_acc(n),b=random_acc(m),c=random_acc(p),ab={0},bc={0},abc={0},acb={0},ba={0};require(merge(a,b,&ab)&&merge(b,c,&bc)&&merge(ab,c,&abc)&&merge(a,bc,&acb)&&merge(b,a,&ba));require(valid(abc)&&eq(abc,acb)&&eq(ab,ba)&&eq(abc,from(exact(a)+exact(b)+exact(c),n+m+p))&&finish(abc)==reference(exact(a)+exact(b)+exact(c)));triples++;}
 printf("PASS boundary_pairs=%zu count_denials=%llu random_triples=%llu\n",len*len,(unsigned long long)denials,(unsigned long long)triples);
}
