/* Host C primitive differential, not a backend compiler execution receipt. */
#include <stdint.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdbool.h>
__extension__ typedef __int128 wide_t;
static uint64_t seed = UINT64_C(0x91e10da5c79e7b1d);
static uint64_t next(void) {
    seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17;
    return seed;
}
static int64_t signed_bits(uint64_t v) {
    int64_t result; memcpy(&result, &v, sizeof result); return result;
}
static unsigned passed, pos_over, neg_over, zero;
static void check(int64_t a, int64_t b) {
    wide_t exact = (wide_t)a * (wide_t)b;
    bool expected = exact < INT64_MIN || exact > INT64_MAX;
    int64_t actual = 0;
    bool overflow = __builtin_mul_overflow(a, b, &actual);
    if (overflow != expected || (!expected && actual != (int64_t)exact)) {
        fprintf(stderr, "mismatch: %" PRId64 " * %" PRId64 "\n", a, b);
        exit(1);
    }
    if (expected) { if (exact > 0) ++pos_over; else ++neg_over; }
    else { ++passed; if (actual == 0) ++zero; }
}
int main(void) {
    const int64_t edge[] = {INT64_MIN, INT64_MIN+1, -INT64_C(3037000501),
        -INT64_C(3037000500), -INT64_C(3037000499), -2, -1, 0, 1, 2,
        INT64_C(3037000499), INT64_C(3037000500), INT64_C(3037000501), INT64_MAX-1, INT64_MAX};
    for (size_t i=0; i<sizeof edge/sizeof edge[0]; ++i)
        for (size_t j=0; j<sizeof edge/sizeof edge[0]; ++j) check(edge[i],edge[j]);
    for (unsigned i=0; i<4096; ++i) {
        uint64_t x=next(), y=next();
        int64_t a=signed_bits(x), b=signed_bits(y);
        int64_t small_a=(int64_t)(x%UINT64_C(65537))-32768;
        int64_t small_b=(int64_t)(y%UINT64_C(65537))-32768;
        check(a,b); check(a,small_b); check(small_a,small_b); check(a,(int64_t)(y%3)-1);
    }
    unsigned total=passed+pos_over+neg_over;
    if (total!=16609 || !passed || !pos_over || !neg_over || !zero) return 2;
    printf("CHECKED_MUL_HOST_PASS total=%u accepted=%u positive_overflow=%u negative_overflow=%u zero=%u\n",total,passed,pos_over,neg_over,zero);
    return 0;
}
