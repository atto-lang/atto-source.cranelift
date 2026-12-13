/* Standalone portable reference; not an Atto compiler implementation. */
#include <stdint.h>
#include <inttypes.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>

static int64_t shift_quotient(int64_t s) {
#if defined(MUTANT_NO_BIAS)
    int64_t adjusted = s;
#elif defined(MUTANT_BIAS_PLUS_ONE)
    int64_t adjusted = s < 0 ? s + 32768 : s;
#else
    int64_t adjusted = s < 0 ? s + 32767 : s;
#endif
    /* Convert modulo 2^64, shift unsigned, then restore the signed high bits.
       No implementation-defined signed right shift or out-of-range cast. */
    int64_t q = (int64_t)((uint64_t)adjusted >> 15);
#ifndef MUTANT_LOGICAL_SHIFT
    if (adjusted < 0) q -= INT64_C(1) << 49;
#endif
    return q;
}
static int64_t finish(int64_t q) {
#ifdef MUTANT_NO_CLAMP
    return q;
#else
    return q < -32768 ? -32768 : q > 32767 ? 32767 : q;
#endif
}
static uint64_t checks;
static void require(int ok, const char *msg) {
    ++checks;
    if (!ok) { fprintf(stderr,"FAIL %s at check=%" PRIu64 "\n",msg,checks); exit(1); }
}
static void test(int64_t s) {
    int64_t q = s / 32768;
    int64_t expected = q < -32768 ? -32768 : q > 32767 ? 32767 : q;
    int64_t actual = shift_quotient(s);
    require(actual == q, "quotient");
    require(finish(actual) == expected, "clamp");
}
int main(void) {
    test(-1); test(-32768); test(INT64_MIN); test(INT64_MAX);
    const int64_t starts[] = {INT64_MIN, -INT64_C(70366596694016), -INT64_C(1073774592), -INT64_C(1073741824), -32768, 0, 32768, INT64_C(1073709056), INT64_C(1073741824), INT64_C(70368744177664), INT64_MAX-32767};
    for (size_t j=0;j<sizeof starts/sizeof starts[0];++j)
        for (int64_t r=0;r<32768;++r) test(starts[j]+r);
    uint64_t rng=UINT64_C(0x91db0251abc84357);
    for (unsigned i=0;i<262144;++i) {
        rng ^= rng<<13; rng ^= rng>>7; rng ^= rng<<17;
        int64_t s = rng <= INT64_MAX ? (int64_t)rng : -1-(int64_t)(UINT64_MAX-rng);
        test(s);
    }
    printf("MACHINE_FINISH_REFERENCE_PASS checks=%" PRIu64 "\n",checks);
    return 0;
}
