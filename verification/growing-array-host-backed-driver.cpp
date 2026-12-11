#include "MultiPoolScopedAllocationV1.hpp"
#include <algorithm>
#include <array>
#include <cstdarg>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <limits>
#include <vector>
using L=atto_multi_pool_v1::Ledger<2,2>;
static void need(bool b){if(!b){std::fputs("host guest mismatch\n",stderr);std::abort();}}
static L* ledger=nullptr;
static unsigned char* current=nullptr;
static bool observed=false;
static std::vector<std::int64_t> lines;
extern "C" int atto_growing_array_host_run(std::int64_t,std::int32_t,void*,std::uint64_t);
extern "C" int __wrap_printf(const char* fmt,...){
 need(std::strcmp(fmt,"%lld\n")==0);
 need(ledger->used()==L::Counts{248,1});
 need(current!=nullptr);
 observed|=std::any_of(current,current+248,[](auto b){return b!=0;});
 va_list args;va_start(args,fmt);auto v=va_arg(args,long long);va_end(args);
 lines.push_back(v);return 1;
}
extern "C" void atto_sequence_print_i64(std::int64_t v){__wrap_printf("%lld\n",static_cast<long long>(v));}
struct Backing{
 L& l;bool fail=false;std::size_t attempts=0,frees=0;
 void* allocate(std::size_t n) noexcept{
  need(n==248&&l.used()==L::Counts{248,1});attempts++;
  if(fail)return nullptr;
  auto p=static_cast<unsigned char*>(std::malloc(n));need(p!=nullptr);
  std::memset(p,0xA5,n);current=p;return p;
 }
 void release(void* p) noexcept{
  need(p==current&&l.used()==L::Counts{248,1});
  need(std::all_of(current,current+248,[](auto b){return b==0;}));
  current=nullptr;frees++;std::free(p);
 }
};
int main(){
 L l({248,1});ledger=&l;Backing backing{l};
 auto peer=l.reserve({std::nullopt,1});need(peer.has_value());
 std::size_t runs=0,success=0,index_errors=0,budget_errors=0;
 for(int budget=8;budget<=248;budget++){
  for(auto index:std::array<std::int64_t,4>{-1,0,1,4294967296LL})for(int repeat=0;repeat<2;repeat++){
   {
    atto_multi_pool_v1::ScopedAllocation<2,2,Backing> scope(l,backing,{248,std::nullopt});
    need(scope.valid()&&scope.data(0)==current);
    const int want=budget<56?12:index<0||index>=3?10:0;
    lines.clear();observed=false;
    const int status=atto_growing_array_host_run(index,budget,scope.data(0),248);
    need(status==want);
    if(want==0){need(observed);need(lines==std::vector<std::int64_t>{index==0?std::numeric_limits<std::int64_t>::min():7,7});success++;}
    else {need(lines.empty());if(want==10)index_errors++;else budget_errors++;}
    need(l.used()==L::Counts{248,1});runs++;
   }
   need(l.used()==L::Counts{0,1}&&current==nullptr);
  }
 }
 need(runs==1928&&success==772&&index_errors==772&&budget_errors==384);
 for(int i=0;i<64;i++){
  backing.fail=true;
  {atto_multi_pool_v1::ScopedAllocation<2,2,Backing> scope(l,backing,{248,std::nullopt});need(!scope.valid());}
  need(l.used()==L::Counts{0,1}&&current==nullptr);
 }
 alignas(8) std::array<unsigned char,256> guard;guard.fill(0xA5);
 for(auto size:std::array<std::uint64_t,4>{0,247,249,~std::uint64_t(0)})
  need(atto_growing_array_host_run(0,56,guard.data(),size)==12);
 need(atto_growing_array_host_run(0,56,nullptr,248)==12);
 need(atto_growing_array_host_run(0,56,guard.data()+1,248)==12);
 for(int budget:std::array<int,4>{-1,0,7,249})
  need(atto_growing_array_host_run(0,budget,guard.data(),248)==12);
 need(std::all_of(guard.begin(),guard.end(),[](auto b){return b==0xA5;}));
 need(backing.attempts==1992&&backing.frees==1928);
 need(l.acknowledge_reclaim(*peer)&&l.used()==L::Counts{0,0});
 std::puts("NATIVE_HOST_ARRAY_PASS runs=1928 success=772 index_errors=772 budget_errors=384 frees=1928 allocation_failures=64 invalid_backing=10");
}
