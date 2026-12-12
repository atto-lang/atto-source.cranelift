// Compile only against a disposable header seeded at UINT64_MAX-2.
// The production header is not changed; all reserve/reclaim code is identical.
#include "MultiPoolReservationLedgerV1.hpp"
#include <array>
#include <barrier>
#include <cstdio>
#include <cstdlib>
#include <thread>
using L=atto_multi_pool_v1::Ledger<2,2>;
static void need(bool ok){if(!ok) std::abort();}
int main(){
    unsigned cases=0, wins=0, rejected=0, retired=0;
    for(unsigned rep=0;rep<64;++rep){
        L l({16,32});
        auto old=l.reserve({8,16});auto peer=l.reserve({8,16});
        need(old.has_value() && peer.has_value());
        need(!l.reserve({0,std::nullopt})); // slot exhaustion even for zero charge
        need(l.acknowledge_reclaim(*old));
        auto last=l.reserve({8,16});need(last.has_value());
        need(!l.acknowledge_reclaim(*old));
        need(l.used()==L::Counts{16,32});
        std::barrier phase(8);
        std::array<unsigned,8> outcomes{};
        std::array<std::thread,8> threads;
        for(unsigned i=0;i<8;++i) threads[i]=std::thread([&,i]{
            phase.arrive_and_wait();
            outcomes[i]=l.acknowledge_reclaim(*last)?1u:0u;
        });
        for(auto& t:threads)t.join();
        unsigned count=0;for(auto n:outcomes)count+=n;
        need(count==1 && l.used()==L::Counts{8,16});
        need(!l.reserve({1,1})); // retired first slot; second still active
        need(l.acknowledge_reclaim(*peer));
        auto last_peer=l.reserve({8,16});need(last_peer.has_value());
        need(!l.acknowledge_reclaim(*peer));
        need(l.acknowledge_reclaim(*last_peer));
        need(l.used()==L::Counts{0,0});
        need(!l.reserve({1,1}) && !l.reserve({0,std::nullopt}));
        need(!l.acknowledge_reclaim(*last) && !l.acknowledge_reclaim(*last_peer));
        ++cases;wins+=count;rejected+=7;retired+=2;
    }
    std::printf("GENERATION_BOUNDARY_PASS cases=%u wins=%u duplicate_denied=%u retired=%u\n",cases,wins,rejected,retired);
}
