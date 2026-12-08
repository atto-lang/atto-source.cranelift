// Stress the actual ledger with bounded slots and many concurrent owners.
#include "MultiPoolReservationLedgerV1.hpp"
#include <algorithm>
#include <array>
#include <barrier>
#include <cstdio>
#include <cstdlib>
#include <thread>
#include <vector>
using L=atto_multi_pool_v1::Ledger<2,16>;
static void need(bool ok){if(!ok) std::abort();}
int main(){
    unsigned cases=0, attempts=0, grants=0, denials=0, moved=0, stale=0;
    for(unsigned workers : {4u,8u,16u,32u}){
        for(unsigned a : {0u,1u,8u,32u}) for(unsigned b : {0u,1u,8u,32u}){
            L l({8*a,16*b});
            std::barrier phase(static_cast<std::ptrdiff_t>(workers+1));
            std::array<unsigned,32> ok{};
            std::vector<std::thread> threads;
            threads.reserve(workers);
            for(unsigned i=0;i<workers;++i) threads.emplace_back([&,i]{
                phase.arrive_and_wait();
                auto r=l.reserve({8,16});
                ok[i]=r.has_value();
                phase.arrive_and_wait();
                phase.arrive_and_wait();
                if(r){
                    auto current=std::move(*r);
                    need(!l.acknowledge_reclaim(*r));
                    need(l.acknowledge_reclaim(current));
                    phase.arrive_and_wait();
                    phase.arrive_and_wait();
                    need(!l.acknowledge_reclaim(current));
                }else{
                    phase.arrive_and_wait();
                    phase.arrive_and_wait();
                }
                phase.arrive_and_wait();
            });
            phase.arrive_and_wait();
            phase.arrive_and_wait();
            unsigned count=0;
            for(unsigned i=0;i<workers;++i) count+=ok[i];
            need(count==std::min({workers,a,b,16u}));
            need(l.used()==L::Counts{8*count,16*count});
            phase.arrive_and_wait();
            phase.arrive_and_wait();
            need(l.used()==L::Counts{0,0});
            // Reuse the lowest slot before stale acknowledgements race.
            auto replacement=l.reserve({8,16});
            need(replacement.has_value()==(count>0));
            phase.arrive_and_wait();
            phase.arrive_and_wait();
            if(replacement){need(l.used()==L::Counts{8,16});need(l.acknowledge_reclaim(*replacement));}
            for(auto& t:threads)t.join();
            need(l.used()==L::Counts{0,0});
            ++cases;attempts+=workers;grants+=count;denials+=workers-count;moved+=count;stale+=count;
        }
    }
    // A full-width request must not overflow capacity accounting.
    L max({UINT64_MAX,UINT64_MAX});
    auto full=max.reserve({UINT64_MAX,UINT64_MAX});need(full.has_value());
    need(!max.reserve({1,std::nullopt}));need(!max.reserve({std::nullopt,1}));
    need(max.acknowledge_reclaim(*full));need(max.used()==L::Counts{0,0});
    std::printf("MANY_OWNER_PASS cases=%u attempts=%u grants=%u denials=%u moved=%u stale=%u max=1\n",cases,attempts,grants,denials,moved,stale);
}
