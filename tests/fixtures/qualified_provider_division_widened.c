#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <limits.h>

/* Actual restricted qualified provider object. The test oracle uses widened
 * arithmetic and never invokes signed i64 division on exceptional operands. */
extern int32_t atto_pkg_v1_706b67_312e302e30_62696c6c696e67_76616c7565_i64a2(
    int64_t, int64_t, int64_t, int64_t, int64_t *);

enum { EXHAUSTIVE = 65536, SEEDED = 32768 };
static uint64_t rng = UINT64_C(0x4f1bbcdc6762d391);
static uint64_t next_bits(void) {
    uint64_t z = (rng += UINT64_C(0x9e3779b97f4a7c15));
    z = (z ^ (z >> 30)) * UINT64_C(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)) * UINT64_C(0x94d049bb133111eb);
    return z ^ (z >> 31);
}
static int64_t as_signed(uint64_t bits) {
    if (bits <= (uint64_t)INT64_MAX) return (int64_t)bits;
    return INT64_MIN + (int64_t)(bits - (UINT64_C(1) << 63));
}

struct observed { int32_t status; int64_t before, value, after; };
static struct observed reference(int64_t a, int64_t b, int64_t initial) {
    struct observed e = {0, 1234567, initial, -1234567};
    if (b == 0) { e.status = 2; return e; }
    const __int128 quotient = (__int128)a / (__int128)b;
    if (quotient < INT64_MIN || quotient > INT64_MAX) {
        e.status = 1;
        return e;
    }
    e.value = (int64_t)quotient;
    return e;
}
static int equal(struct observed a, struct observed b) {
    return a.status == b.status && a.before == b.before &&
           a.value == b.value && a.after == b.after;
}
static void require(int ok, const char *what) {
    if (!ok) { fprintf(stderr, "%s\n", what); exit(1); }
}
/* Independent unsigned restoring division: no signed or unsigned divide.
 * At each step r < d <= 2^63, so shifting r and adding one bit fits u64.
 * q*d+r equals the processed dividend prefix. */
static uint64_t magnitude(int64_t value) {
    const uint64_t bits = (uint64_t)value;
    return value < 0 ? UINT64_C(0) - bits : bits;
}
static struct observed restoring_reference(int64_t a, int64_t b, int64_t initial) {
    struct observed e = {0, 1234567, initial, -1234567};
    if (b == 0) { e.status = 2; return e; }
    const uint64_t n = magnitude(a), d = magnitude(b);
    uint64_t q = 0, r = 0;
    for (unsigned bit = 64; bit-- > 0;) {
        r = (r << 1) | ((n >> bit) & UINT64_C(1));
        if (r >= d) {
            r -= d;
            q |= UINT64_C(1) << bit;
        }
        require(r < d, "restoring remainder invariant");
    }
    require((__uint128_t)q * d + r == n, "restoring decomposition invariant");
    const int negative = (a < 0) != (b < 0);
    if (!negative && q > (uint64_t)INT64_MAX) { e.status = 1; return e; }
    e.value = as_signed(negative ? UINT64_C(0) - q : q);
    return e;
}
static unsigned count[3];
static void check(int64_t a, int64_t b, int64_t initial) {
    const struct observed expected = reference(a,b,initial);
    require(equal(expected,restoring_reference(a,b,initial)),
            "independent restoring oracle mismatch");
    int64_t guarded[3] = {1234567,initial,-1234567};
    const int32_t status =
        atto_pkg_v1_706b67_312e302e30_62696c6c696e67_76616c7565_i64a2(
            a,b,77,88,&guarded[1]);
    const struct observed actual = {status,guarded[0],guarded[1],guarded[2]};
    require(equal(actual,expected),"qualified division observation mismatch");
    ++count[expected.status];
}
static void negative_controls(void) {
    struct observed e = reference(INT64_MIN,-1,17);
    struct observed m = e; m.status = 0;
    require(!equal(e,m),"missing overflow control");
    e = reference(9,0,17);
    m = e; m.value = 99;
    require(!equal(e,m),"failure publication control");
    e = reference(-7,3,17);
    m = e; m.value = -3;
    require(!equal(e,m),"floor division control");
    m = e; m.before = 0;
    require(!equal(e,m),"left canary control");
    m = e; m.after = 0;
    require(!equal(e,m),"right canary control");
}
int main(void) {
    negative_controls();
    for (int a=-128; a<=127; ++a)
        for (int b=-128; b<=127; ++b)
            check(a,b,as_signed(next_bits()));
    require(count[0]==65280 && count[1]==0 && count[2]==256,
            "exhaustive signed i8 input-domain counts");
    for (unsigned i=0; i<SEEDED; ++i) {
        int64_t a=as_signed(next_bits());
        int64_t b=as_signed(next_bits());
        switch (i % 8) {
            case 0: b=0; break;
            case 1: a=INT64_MIN; b=-1; break;
            case 2: b=1; break;
            case 3: b=-1; break;
            case 4: b=INT64_MIN; break;
            case 5: b=(int64_t)(UINT64_C(1) << (i%63)); break;
            case 6: b=-(int64_t)(UINT64_C(1) << (i%63)); break;
            default: break;
        }
        check(a,b,as_signed(next_bits()));
    }
    require(count[0]+count[1]+count[2]==EXHAUSTIVE+SEEDED,"case count");
    require(count[0]==89856 && count[1]==4096 && count[2]==4352,
            "exact deterministic full-domain sample counts");
    printf("QUALIFIED_DIVISION_WIDENED_PASS cases=%u success=%u overflow=%u zero=%u controls=5\n",
           EXHAUSTIVE+SEEDED,count[0],count[1],count[2]);
    return 0;
}
