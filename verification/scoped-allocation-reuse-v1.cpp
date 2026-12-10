// Shared native host scope: slot exhaustion, retry and stale receipt isolation.
#include "MultiPoolScopedAllocationV1.hpp"
#include <array>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <optional>
using L = atto_multi_pool_v1::Ledger<2,2>;
static void need(bool ok) { if (!ok) std::abort(); }
struct Backing {
    L& ledger;
    L::Counts expected;
    int fail;
    unsigned attempts=0, releases=0;
    std::array<void*,2> live{};
    void* allocate(std::size_t n) noexcept {
        need(ledger.used()==expected && attempts<2);
        unsigned i=attempts++;
        need(n==(i==0?8u:16u));
        if(static_cast<int>(i)==fail) return nullptr;
        live[i]=std::malloc(n);
        need(live[i]!=nullptr);
        return live[i];
    }
    void release(void* p) noexcept {
        need(ledger.used()==expected && p!=nullptr);
        unsigned i=p==live[0]?0u:1u;
        need(p==live[i]);
        live[i]=nullptr;
        ++releases;
        std::free(p);
    }
};
int main() {
    unsigned retries=0, exhausted=0, stale=0;
    for (std::uint64_t a=1;a<=8;++a) for (std::uint64_t b=1;b<=8;++b) {
        L ledger({a+8,b+16});
        auto peer=ledger.reserve({a,b}); need(peer.has_value());
        // Occupy the other receipt slot without consuming any payload bytes.
        auto blocker=ledger.reserve({0,std::nullopt}); need(blocker.has_value());
        Backing denied{ledger,{a+8,b+16},-1};
        { atto_multi_pool_v1::ScopedAllocation<2,2,Backing> s(ledger,denied,{8,16});
          need(!s.valid() && s.data(0)==nullptr && s.data(1)==nullptr); }
        need(denied.attempts==0 && denied.releases==0 && ledger.used()==L::Counts{a,b});
        ++exhausted;
        need(ledger.acknowledge_reclaim(*blocker));
        for(int fail : {0,1,-1,-1}) {
            Backing backing{ledger,{a+8,b+16},fail};
            {
                atto_multi_pool_v1::ScopedAllocation<2,2,Backing> s(ledger,backing,{8,16});
                need(s.valid()==(fail==-1));
                auto expected=fail==-1?L::Counts{a+8,b+16}:L::Counts{a,b};
                need(ledger.used()==expected);
                need(!ledger.acknowledge_reclaim(*blocker) && ledger.used()==expected);
                ++stale;
                need(s.data(2)==nullptr);
                if(fail==-1) need(s.data(0)!=nullptr && s.data(1)!=nullptr);
                else need(s.data(0)==nullptr && s.data(1)==nullptr);
            }
            need(ledger.used()==L::Counts{a,b} && backing.live[0]==nullptr && backing.live[1]==nullptr);
            need(backing.attempts==(fail==0?1u:2u));
            need(backing.releases==(fail==0?0u:fail==1?1u:2u));
            ++retries;
        }
        need(ledger.acknowledge_reclaim(*peer) && ledger.used()==L::Counts{0,0});
        need(!ledger.acknowledge_reclaim(*peer) && ledger.used()==L::Counts{0,0});
        ++stale;
    }
    need(retries==256 && exhausted==64 && stale==320);
    std::printf("SCOPED_ALLOCATION_REUSE_PASS retries=%u exhausted=%u stale=%u\n",retries,exhausted,stale);
}
