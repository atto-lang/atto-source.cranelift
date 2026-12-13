// Tests the actual emitted native guest ABI, not a substitute Array implementation.
// Caller provides exclusive, aligned 248-byte live backing with adjacent canaries.
#include <algorithm>
#include <array>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <limits>
#include <vector>
extern "C" int atto_growing_array_host_run(std::int64_t, std::int32_t, void*, std::uint64_t);
static std::vector<std::int64_t> lines;
extern "C" void atto_sequence_print_i64(std::int64_t v) { lines.push_back(v); }
static void need(bool v) { if (!v) { std::fputs("array boundary mismatch\n", stderr); std::abort(); } }
static constexpr auto lo = std::numeric_limits<std::int64_t>::min();
static constexpr auto hi = std::numeric_limits<std::int64_t>::max();
static constexpr std::int64_t canary = 0x1357246813572468LL;
static constexpr std::int64_t dirty = 0x5252525252525252LL;
int main(int argc, char** argv) {
    need(argc == 2);
    const int count = std::atoi(argv[1]);
    need(count == 16 || count == 17);
    alignas(8) std::array<std::int64_t,33> storage{};
    auto* backing = storage.data()+1;
    auto reset = [&] { storage.fill(dirty); storage.front()=canary; storage.back()=canary; lines.clear(); };
    auto guards = [&] { need(storage.front()==canary && storage.back()==canary); };
    auto empty = [&] { need(std::all_of(backing,backing+31,[](auto x){return x==0;})); guards(); };
    auto unchanged = [&] { need(std::all_of(backing,backing+31,[](auto x){return x==dirty;})); guards(); need(lines.empty()); };
    std::size_t runs=0, success=0, index_denials=0, budget_denials=0;
    for (int budget=8; budget<=248; ++budget) {
        for (auto index : std::array<std::int64_t,8>{lo,-1,0,1,7,15,16,hi}) {
            for (int repeat=0; repeat<2; ++repeat) {
                reset();
                const int want = count==17 || budget<248 ? 12 : (index<0 || index>=16 ? 10 : 0);
                need(atto_growing_array_host_run(index,budget,backing,248)==want);
                empty(); ++runs;
                if (want==0) {
                    const auto selected = index==0 ? lo : index==15 ? hi : 100+index;
                    need(lines==std::vector<std::int64_t>{selected,lo,hi,16});
                    ++success;
                } else {
                    need(lines.empty());
                    if (want==10) ++index_denials; else ++budget_denials;
                }
            }
        }
    }
    for (int budget : std::array<int,6>{std::numeric_limits<int>::min(),-1,0,7,249,std::numeric_limits<int>::max()}) {
        reset(); need(atto_growing_array_host_run(0,budget,backing,248)==12); unchanged();
    }
    for (auto extent : std::array<std::uint64_t,4>{0,247,249,~std::uint64_t(0)}) {
        reset(); need(atto_growing_array_host_run(0,248,backing,extent)==12); unchanged();
    }
    reset(); need(atto_growing_array_host_run(0,248,nullptr,248)==12); unchanged();
    reset(); need(atto_growing_array_host_run(0,248,reinterpret_cast<unsigned char*>(backing)+1,248)==12); unchanged();
    need(runs==3856);
    if (count==16) need(success==8 && index_denials==8 && budget_denials==3840);
    else need(success==0 && index_denials==0 && budget_denials==3856);
    std::printf("HOST_ARRAY_FULL_PASS count=%d runs=%zu success=%zu index_denials=%zu budget_denials=%zu invalid=12\n",
                count,runs,success,index_denials,budget_denials);
}
