#include <cstdint>
#include <cstdio>
extern "C" std::int32_t oreslang_scalar_entry(std::int64_t,std::int64_t,std::int64_t,std::int64_t,std::int64_t*);
#ifndef EXPECT_TRAP
#define EXPECT_TRAP 0
#endif
int atto_guest_entry(){
 std::int64_t value=-1;
 auto status=oreslang_scalar_entry(0,0,0,0,&value);
 if(EXPECT_TRAP){if(status!=1)return 1;std::puts("trap");return 0;}
 if(status!=0||value!=42)return 1;
 std::puts("42");return 0;
}
