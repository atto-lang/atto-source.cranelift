/* Standalone C reference, NOT an Atto compiler implementation. */
#include <stdint.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <inttypes.h>

typedef struct { int64_t n, sum; } Acc;
static bool valid(Acc a) {
    return a.n >= 0 && a.n <= 65536 &&
           a.sum >= -INT64_C(1073709056)*a.n &&
           a.sum <= INT64_C(1073741824)*a.n;
}
static bool i16(int32_t x) { return x >= -32768 && x <= 32767; }
static bool append(Acc *a, int32_t x, int32_t y) {
    if (!valid(*a) || a->n == 65536 || !i16(x) || !i16(y)) return false;
    const int32_t product = x*y;
    a->sum += product;
    ++a->n;
    return true;
}
static bool combine(Acc *a, Acc b) {
    if (!valid(*a) || !valid(b) || a->n+b.n > 65536) return false;
    a->sum += b.sum;
    a->n += b.n;
    return true;
}
static uint64_t checks;
static void require(bool b, const char *what) {
    ++checks;
    if (!b) { fprintf(stderr,"FAIL: %s at check %" PRIu64 "\n",what,checks); exit(1); }
}
static bool equal(Acc a, Acc b) { return a.n==b.n && a.sum==b.sum; }
static void one(int32_t x, int32_t y) {
    Acc a={0,0};
    require(append(&a,x,y),"product admission");
    require(a.n==1 && a.sum==(int64_t)x*(int64_t)y,"independent wide product");
    require(valid(a),"product invariant");
}
int main(void) {
    const int32_t ends[]={-32768,-32767,-1,0,1,32766,32767};
    for(int32_t x=-128;x<=127;++x) for(int32_t y=-128;y<=127;++y) one(x,y);
    for(int32_t x=-32768;x<=32767;++x) {
        for(size_t j=0;j<sizeof ends/sizeof ends[0];++j) { one(x,ends[j]); one(ends[j],x); }
    }
    const int32_t pairs[][2]={{-32768,-32768},{-32768,32767},{32767,32767},{-1,1}};
    for(size_t j=0;j<sizeof pairs/sizeof pairs[0];++j) {
        Acc all={0,0},left={0,0},right={0,0};
        const int64_t p=(int64_t)pairs[j][0]*pairs[j][1];
        for(int64_t n=1;n<=65536;++n) {
            require(append(&all,pairs[j][0],pairs[j][1]),"prefix admitted");
            require(all.n==n && all.sum==n*p && valid(all),"exact prefix invariant");
            require(append(n<=32768?&left:&right,pairs[j][0],pairs[j][1]),"split prefix admitted");
        }
        require(combine(&left,right) && equal(left,all),"split merge equals sequential");
        Acc save=all;
        require(!append(&all,1,1) && equal(all,save),"full count reject and stutter");
        require(!combine(&all,(Acc){1,1}) && equal(all,save),"full merge reject and stutter");
    }
    /* Every split of a full-size positive and negative extremal prefix. */
    for(int64_t k=0;k<=65536;++k) {
        Acc a={k,k*INT64_C(1073741824)},b={65536-k,(65536-k)*INT64_C(1073741824)};
        require(combine(&a,b) && a.n==65536 && a.sum==INT64_C(70368744177664),"positive partition");
        a=(Acc){k,-k*INT64_C(1073709056)}; b=(Acc){65536-k,-(65536-k)*INT64_C(1073709056)};
        require(combine(&a,b) && a.n==65536 && a.sum==-INT64_C(70366596694016),"negative partition");
    }
    const Acc bad[]={{-1,0},{65537,0},{0,1},{1,1073741825},{1,-1073709057},{INT64_MAX,INT64_MAX},{INT64_MIN,INT64_MIN}};
    for(size_t i=0;i<sizeof bad/sizeof bad[0];++i) {
        Acc a=bad[i]; require(!append(&a,1,1) && equal(a,bad[i]),"invalid prefix reject and stutter");
        a=(Acc){0,0}; require(!combine(&a,bad[i]) && equal(a,(Acc){0,0}),"invalid merge reject and stutter");
    }
    const int32_t invalid[]={INT32_MIN,-32769,32768,INT32_MAX};
    for(size_t i=0;i<sizeof invalid/sizeof invalid[0];++i) {
        Acc a={1,1}; require(!append(&a,invalid[i],1) && equal(a,(Acc){1,1}),"bad left operand");
        require(!append(&a,1,invalid[i]) && equal(a,(Acc){1,1}),"bad right operand");
    }
    printf("Q15_REFERENCE_PASS checks=%" PRIu64 "\n",checks);
}
