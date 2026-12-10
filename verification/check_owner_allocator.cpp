#include "owner_allocator.hpp"
#include <algorithm>
#include <barrier>
#include <iostream>
#include <thread>
#include <vector>
using namespace atto_reference;
using U=std::uint64_t;
constexpr U MAX=std::numeric_limits<U>::max();
void check(bool ok){if(!ok)throw std::runtime_error("owner allocator invariant");}
int main(){
    constexpr unsigned workers=8, per=4096;
    std::vector<std::vector<U>> slots(workers);
    auto run=[&](auto allocate,unsigned count){
        std::barrier start(workers);
        std::vector<std::thread> threads;
        for(unsigned i=0;i<workers;++i){slots[i].clear();threads.emplace_back([&,i]{start.arrive_and_wait();for(unsigned j=0;j<count;++j){auto id=allocate();if(id)slots[i].push_back(*id);}});}
        for(auto& t:threads)t.join();
        std::vector<U> all;for(auto& s:slots)all.insert(all.end(),s.begin(),s.end());
        std::sort(all.begin(),all.end());return all;
    };
    auto all=run([]{return std::optional<U>(allocate_task_owner());},per);
    check(all.size()==workers*per);
    for(U i=0;i<all.size();++i)check(all[i]==i+1);
    check(allocate_task_owner()==all.size()+1);
    OwnerAllocator edge(MAX-16);
    all=run([&]{return edge.allocate();},64);
    check(all.size()==17);for(U i=0;i<all.size();++i)check(all[i]==MAX-16+i);
    for(unsigned i=0;i<128;++i)check(!edge.allocate());
    OwnerAllocator exhausted(0);check(!exhausted.allocate());
    std::cout<<"OWNER_ALLOCATOR_PASS normal=32768 boundary_attempts=512 boundary_success=17 post_exhaustion=128\n";
}
