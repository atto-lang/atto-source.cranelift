// Actual shared C++ allocation scope, including partial physical failure.
#include "MultiPoolScopedAllocationV1.hpp"
#include <array>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <optional>
#include <vector>
using L = atto_multi_pool_v1::Ledger<2,4>;
static void need(bool ok) { if (!ok) std::abort(); }
struct Backing {
    L& ledger;
    L::Counts charge;
    int fail_at;
    std::array<void*,2> live{};
    int attempts=0, releases=0;
    std::vector<int> order;
    void* allocate(std::size_t n) noexcept {
        need(ledger.used()==charge && attempts<2);
        const int i=attempts++;
        need(n==static_cast<std::size_t>(i==0?8:16));
        if(i==fail_at) return nullptr;
        live[i]=std::malloc(n);
        need(live[i]!=nullptr);
        return live[i];
    }
    void release(void* p) noexcept {
        need(ledger.used()==charge);
        const int i=p==live[0]?0:1;
        need(p!=nullptr && p==live[i]);
        order.push_back(i);
        live[i]=nullptr;
        ++releases;
        std::free(p);
    }
};
int main(){
    std::size_t cases=0,attempts=0,releases=0,denied=0;
    for(std::uint64_t a=1;a<=8;++a) for(std::uint64_t b=1;b<=8;++b){
        for(int fail : {-1,0,1}){
            L l({a+8,b+16});
            auto peer=l.reserve({a,b});need(peer.has_value());
            Backing backing{l,{a+8,b+16},fail,{},0,0,{}};
            {
                atto_multi_pool_v1::ScopedAllocation<2,4,Backing> scope(l,backing,{8,16});
                need(scope.valid()==(fail==-1));
                if(fail==-1){
                    need(scope.data(0)==backing.live[0] && scope.data(1)==backing.live[1]);
                    need(scope.data(0)!=nullptr && scope.data(1)!=nullptr && scope.data(0)!=scope.data(1));
                    need(l.used()==L::Counts{a+8,b+16});
                    need(!l.reserve({1,std::nullopt}).has_value());
                }else{
                    need(scope.data(0)==nullptr && scope.data(1)==nullptr);
                    need(l.used()==L::Counts{a,b});
                }
            }
            need(l.used()==L::Counts{a,b} && backing.live[0]==nullptr && backing.live[1]==nullptr);
            need(backing.attempts==(fail==0?1:2));
            need(backing.releases==(fail==-1?2:fail==1?1:0));
            const std::vector<int> expected=fail==-1?std::vector<int>{0,1}:fail==1?std::vector<int>{0}:std::vector<int>{};
            need(backing.order==expected);
            attempts+=backing.attempts; releases+=backing.releases; ++cases;
            need(l.acknowledge_reclaim(*peer) && l.used()==L::Counts{0,0});
        }
        for(int short_pool=0;short_pool<2;++short_pool){
            L l({a+8-(short_pool==0),b+16-(short_pool==1)});
            auto peer=l.reserve({a,b});need(peer.has_value());
            Backing backing{l,{a+8,b+16},-1,{},0,0,{}};
            {atto_multi_pool_v1::ScopedAllocation<2,4,Backing> scope(l,backing,{8,16});
             need(!scope.valid() && scope.data(0)==nullptr && scope.data(1)==nullptr);}
            need(backing.attempts==0 && backing.releases==0 && l.used()==L::Counts{a,b});
            need(l.acknowledge_reclaim(*peer) && l.used()==L::Counts{0,0});++denied;
        }
    }
    need(cases==192 && attempts==320 && releases==192 && denied==128);
    std::printf("PARTIAL_ALLOCATION_ACTUAL_PASS cases=%zu attempts=%zu releases=%zu denied=%zu\n",cases,attempts,releases,denied);
}
