#include <assert.h>
#include <stdint.h>
#include <stdio.h>
/* The versioned export name is the hex encoding of pkg, 1.0.0,
   billing, value and the two-argument signed i64 ABI. */
extern int32_t atto_pkg_v1_706b67_312e302e30_62696c6c696e67_76616c7565_i64a2(
    int64_t, int64_t, int64_t, int64_t, int64_t *);
int main(void) {
    const int64_t values[] = {INT64_MIN, INT64_MIN+1, -100, -7, -1, 0,
                              1, 2, 7, 100, INT64_MAX-1, INT64_MAX};
    const int64_t sentinels[] = {INT64_MIN, 0, INT64_MAX};
    unsigned success=0, zero=0, overflow=0;
    for (unsigned i=0; i<sizeof values/sizeof *values; ++i)
      for (unsigned j=0; j<sizeof values/sizeof *values; ++j)
        for (unsigned k=0; k<sizeof sentinels/sizeof *sentinels; ++k) {
            const int64_t a=values[i], b=values[j], initial=sentinels[k];
            int64_t guarded[3] = {1234567, initial, -1234567};
            int32_t rc=atto_pkg_v1_706b67_312e302e30_62696c6c696e67_76616c7565_i64a2(
                a,b,77,88,&guarded[1]);
            assert(guarded[0]==1234567 && guarded[2]==-1234567);
            if (b==0) { assert(rc==2 && guarded[1]==initial); ++zero; }
            else if (a==INT64_MIN && b==-1) {
                assert(rc==1 && guarded[1]==initial); ++overflow;
            } else {
                assert(rc==0 && guarded[1]==a/b); ++success;
            }
        }
    assert(success==393 && zero==36 && overflow==3);
    puts("QUALIFIED_PROVIDER_DIVISION_NATIVE_PASS cases=432 success=393 zero=36 overflow=3");
    return 0;
}
