/* Standalone WebAssembly SIMD reference, not Atto-generated Wasm. */
#include <stdint.h>
#include <wasm_simd128.h>
#define MAX_COUNT 65536
static int16_t a[MAX_COUNT], b[MAX_COUNT];
__attribute__((export_name("a_ptr"))) uint32_t a_ptr(void) { return (uint32_t)(uintptr_t)a; }
__attribute__((export_name("b_ptr"))) uint32_t b_ptr(void) { return (uint32_t)(uintptr_t)b; }
__attribute__((export_name("dot"))) int64_t dot(int32_t n) {
    if (n < 1 || n > MAX_COUNT) return INT64_MIN;
    int64_t total = 0;
    int32_t i = 0;
    for (; i+8 <= n; i+=8) {
        v128_t x = wasm_v128_load(a+i), y = wasm_v128_load(b+i);
        v128_t lo = wasm_i32x4_extmul_low_i16x8(x,y);
        v128_t hi = wasm_i32x4_extmul_high_i16x8(x,y);
#ifdef MUTANT_NARROW
        v128_t narrow = wasm_i32x4_add(lo,hi);
        total += (int64_t)wasm_i32x4_extract_lane(narrow,0) + wasm_i32x4_extract_lane(narrow,1) + wasm_i32x4_extract_lane(narrow,2) + wasm_i32x4_extract_lane(narrow,3);
#else
        v128_t acc = wasm_i64x2_add(wasm_i64x2_extend_low_i32x4(lo),wasm_i64x2_extend_high_i32x4(lo));
        acc = wasm_i64x2_add(acc,wasm_i64x2_extend_low_i32x4(hi));
        acc = wasm_i64x2_add(acc,wasm_i64x2_extend_high_i32x4(hi));
        total += wasm_i64x2_extract_lane(acc,0) + wasm_i64x2_extract_lane(acc,1);
#endif
    }
#ifndef MUTANT_TAIL
    for (;i<n;++i) total += (int64_t)a[i]*b[i];
#endif
    return total;
}
__attribute__((export_name("finish"))) int32_t finish(int32_t n) {
    int64_t sum = dot(n);
    if (sum == INT64_MIN) return INT32_MIN;
    int64_t q = sum / 32768;
    return q > 32767 ? 32767 : q < -32768 ? -32768 : (int32_t)q;
}
