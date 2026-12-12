/*
 * Compiled-guest check of the SHARED stdlib module
 * atto-common-source stdlib/core/deploy_route.atto, built UNMODIFIED by the
 * Cranelift backend (closed linked-native objects). Two objects are linked:
 *   bucket_entry(salt_hi, salt_lo, key_hi, key_lo)   -> deploy_bucket_v1
 *   pred_entry(op, a, b, _)                          -> routing predicates
 * Entry ABI: (i64, i64, i64, i64, i64* out) -> i32 status (0 = ok).
 * The reference below is an independent C splitmix64; the vector file is
 * the shared normative contract.
 * Usage: guest <bucket-vectors-v1.txt>
 */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

int32_t bucket_entry(int64_t, int64_t, int64_t, int64_t, int64_t*);
int32_t pred_entry(int64_t, int64_t, int64_t, int64_t, int64_t*);

#define CHECK(x) do { if (!(x)) { fprintf(stderr, "ATTO_STDLIB_DEPLOY_ROUTE_CRANELIFT_FAIL line %d: %s\n", __LINE__, #x); exit(1); } } while (0)

static uint32_t reference(uint64_t salt, uint64_t key) {
    uint64_t z = (key ^ salt) + UINT64_C(0x9e3779b97f4a7c15);
    z = (z ^ (z >> 30)) * UINT64_C(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)) * UINT64_C(0x94d049bb133111eb);
    z ^= z >> 31;
    return (uint32_t)(z % 10000u);
}

static int64_t bucket(uint64_t salt, uint64_t key) {
    int64_t out = -7;
    CHECK(bucket_entry((int64_t)(salt >> 32), (int64_t)(salt & 0xffffffffu),
                       (int64_t)(key >> 32), (int64_t)(key & 0xffffffffu), &out) == 0);
    return out;
}

static int64_t pred(int64_t op, int64_t a, int64_t b) {
    int64_t out = -7;
    CHECK(pred_entry(op, a, b, 0, &out) == 0);
    return out;
}

int main(int argc, char** argv) {
    CHECK(argc == 2);
    FILE* f = fopen(argv[1], "r");
    CHECK(f);
    char line[256];
    int vectors = 0;
    while (fgets(line, sizeof line, f)) {
        if (line[0] == '#' || line[0] == '\n') continue;
        unsigned long long salt, key; unsigned b;
        CHECK(sscanf(line, "%llx %llx %u", &salt, &key, &b) == 3);
        CHECK(bucket(salt, key) == (int64_t)b);
        ++vectors;
    }
    fclose(f);
    CHECK(vectors >= 32);
    const uint64_t salt = UINT64_C(0xA770DE9107);
    unsigned hit = 0;
    for (uint64_t i = 0; i < 100000; ++i) {
        const uint64_t key = i * UINT64_C(0x9E3779B97F4A7C15);
        CHECK(bucket(salt, key) == reference(salt, key));
        CHECK(bucket(~salt, i) == reference(~salt, i));
        hit += bucket(salt, i) < 100;
    }
    CHECK(hit >= 900 && hit <= 1100);
    int64_t out = 0;
    CHECK(bucket_entry(-1, 0, 0, 0, &out) == 0 && out == -1);
    CHECK(bucket_entry(0, 0, INT64_C(4294967296), 0, &out) == 0 && out == -1);
    CHECK(pred(1, 99, 100) == 1 && pred(1, 100, 100) == 0);
    CHECK(pred(1, -1, 100) == 0 && pred(1, 5, 10001) == 0);
    CHECK(pred(2, 1, 0) == 2 && pred(2, 0, 0) == -1 && pred(2, INT64_MAX - 1, 0) == -1);
    CHECK(pred(3, 0, 0) == 1 && pred(3, 10000, 0) == 1 && pred(3, 10001, 0) == 0 && pred(3, -1, 0) == 0);
    CHECK(pred(4, 3, 3) == 1 && pred(4, 2, 3) == 0 && pred(4, 0, 0) == 0);
    printf("ATTO_STDLIB_DEPLOY_ROUTE_CRANELIFT_GUEST_PASS vectors=%d native_equal=200000 one_percent=%u\n",
           vectors, hit);
    return 0;
}
