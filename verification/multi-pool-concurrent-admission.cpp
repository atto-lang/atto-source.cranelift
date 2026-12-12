// Two competing native reservations, held simultaneously until observed.
#include "MultiPoolReservationLedgerV1.hpp"
#include <array>
#include <barrier>
#include <cstdio>
#include <cstdlib>
#include <thread>
using L = atto_multi_pool_v1::Ledger<2,4>;
static void need(bool ok) { if (!ok) std::abort(); }
int main() {
    unsigned cases=0, granted=0, denied=0, replays=0;
    for (unsigned repeat=0; repeat<64; ++repeat) {
        for (unsigned a=0; a<=2; ++a) for (unsigned b=0; b<=2; ++b) {
            L ledger({8*a,16*b});
            L foreign({16,32});
            auto foreign0=foreign.reserve({8,16});
            auto foreign1=foreign.reserve({8,16});
            need(foreign0.has_value() && foreign1.has_value());
            std::barrier phase(3);
            std::array<bool,2> success{};
            auto worker=[&](unsigned i) {
                phase.arrive_and_wait();
                auto r=ledger.reserve({8,16});
                success[i]=r.has_value();
                phase.arrive_and_wait();
                phase.arrive_and_wait();
                if(r) {
                    need(!foreign.acknowledge_reclaim(*r));
                    need(ledger.acknowledge_reclaim(*r));
                }
                phase.arrive_and_wait();
                phase.arrive_and_wait();
                if(r) need(!ledger.acknowledge_reclaim(*r));
                phase.arrive_and_wait();
            };
            std::thread x(worker,0), y(worker,1);
            phase.arrive_and_wait();
            phase.arrive_and_wait();
            const unsigned n=unsigned(success[0])+unsigned(success[1]);
            const unsigned expected=a<b?a:b;
            need(n==expected && ledger.used()==L::Counts{8*n,16*n});
            phase.arrive_and_wait();
            phase.arrive_and_wait();
            need(ledger.used()==L::Counts{0,0});
            auto replacement=ledger.reserve({8,16});
            need(replacement.has_value()==(expected>0));
            phase.arrive_and_wait();
            phase.arrive_and_wait();
            if(replacement) {
                need(ledger.used()==L::Counts{8,16});
                need(ledger.acknowledge_reclaim(*replacement));
            }
            x.join(); y.join();
            need(ledger.used()==L::Counts{0,0} && foreign.used()==L::Counts{16,32});
            need(foreign.acknowledge_reclaim(*foreign0));
            need(foreign.acknowledge_reclaim(*foreign1));
            need(foreign.used()==L::Counts{0,0});
            ++cases; granted+=n; denied+=2-n; replays+=n;
        }
    }
    need(cases==576 && granted==320 && denied==832 && replays==320);
    std::printf("CONCURRENT_ADMISSION_PASS cases=%u granted=%u denied=%u replays=%u\n",cases,granted,denied,replays);
}
