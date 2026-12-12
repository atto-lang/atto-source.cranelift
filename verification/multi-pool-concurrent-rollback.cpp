// Actual shared ledger: independent peer admission while physical callbacks run.
#include "MultiPoolScopedAllocationV1.hpp"
#include <array>
#include <barrier>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <thread>
using L = atto_multi_pool_v1::Ledger<2,4>;
static void need(bool ok) { if (!ok) std::abort(); }
struct Backing {
    L& ledger;
    L::Counts charge;
    std::barrier<>& rendezvous;
    int fail;
    int attempts=0, frees=0;
    std::array<void*,2> live{};
    void observe() noexcept {
        need(ledger.used()==charge);
        rendezvous.arrive_and_wait();
        rendezvous.arrive_and_wait();
        need(ledger.used()==charge);
    }
    void* allocate(std::size_t n) noexcept {
        const int i=attempts++;
        need(i<2 && n==static_cast<std::size_t>(i==0?8:16));
        observe();
        if(i==fail) return nullptr;
        live[i]=std::malloc(n);
        need(live[i]!=nullptr);
        return live[i];
    }
    void release(void* p) noexcept {
        const int i=p==live[0]?0:1;
        need(p!=nullptr && p==live[i]);
        observe();
        live[i]=nullptr;
        ++frees;
        std::free(p);
    }
};
int main(){
    std::size_t cases=0, callbacks=0, denied=0, readmitted=0;
    for(std::uint64_t a=1;a<=8;++a) for(std::uint64_t b=1;b<=8;++b) for(int fail : {-1,0,1}){
        L ledger({a+8,b+16});
        auto peer=ledger.reserve({a,b});need(peer.has_value());
        std::barrier rendezvous(2);
        Backing backing{ledger,{a+8,b+16},rendezvous,fail};
        const int events=fail==-1?4:fail==0?1:3;
        std::thread competing([&]{
            for(int i=0;i<events;++i){
                rendezvous.arrive_and_wait();
                need(ledger.used()==L::Counts{a+8,b+16});
                need(!ledger.reserve({1,std::nullopt}).has_value());
                need(!ledger.reserve({std::nullopt,1}).has_value());
                rendezvous.arrive_and_wait();
            }
            rendezvous.arrive_and_wait();
            need(ledger.used()==L::Counts{a,b});
            auto next=ledger.reserve({8,16});need(next.has_value());
            need(ledger.used()==L::Counts{a+8,b+16});
            need(ledger.acknowledge_reclaim(*next));
            rendezvous.arrive_and_wait();
        });
        {
            atto_multi_pool_v1::ScopedAllocation<2,4,Backing> scope(ledger,backing,{8,16});
            need(scope.valid()==(fail==-1));
            need((scope.data(0)!=nullptr)==(fail==-1));
            need((scope.data(1)!=nullptr)==(fail==-1));
        }
        rendezvous.arrive_and_wait();
        rendezvous.arrive_and_wait();
        competing.join();
        need(backing.attempts==(fail==0?1:2));
        need(backing.frees==(fail==-1?2:fail==1?1:0));
        need(backing.live[0]==nullptr && backing.live[1]==nullptr);
        need(ledger.used()==L::Counts{a,b});
        need(ledger.acknowledge_reclaim(*peer));
        need(ledger.used()==L::Counts{0,0});
        ++cases; callbacks+=events; denied+=2*events; ++readmitted;
    }
    need(cases==192 && callbacks==512 && denied==1024 && readmitted==192);
    std::printf("CONCURRENT_ROLLBACK_PASS cases=%zu callbacks=%zu denied=%zu readmitted=%zu\n",cases,callbacks,denied,readmitted);
}
