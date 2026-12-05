// Independent narrow reference: two retired slots, a saturated version,
// one-shot settlement, real-time history precedence. Not a backend runtime.
#include <algorithm>
#include <array>
#include <atomic>
#include <barrier>
#include <cstdint>
#include <iostream>
#include <stdexcept>
#include <thread>
using W=std::uint64_t;
constexpr W version=~W{3};
constexpr W initial=version|3;
void need(bool ok,const char* msg){if(!ok)throw std::runtime_error(msg);}
struct Event { unsigned begin{},end{},slot{}; bool result{}; };
bool oracle(W& word,unsigned slot){
    const W mask=W{1}<<slot;
    if(!(word&mask))return false;
    word&=~mask;return true;
}
bool settle(std::atomic<W>& word,unsigned slot){
    const W mask=W{1}<<slot;
    auto old=word.load(std::memory_order_acquire);
    while(old&mask){
        const W next=old&~mask;
        if(word.compare_exchange_strong(old,next,std::memory_order_acq_rel,std::memory_order_acquire))return true;
    }
    return false;
}
bool check(const std::array<Event,3>& events,W final,bool enforce_order=true){
    std::array<unsigned,3> order{0,1,2};
    do {
        W word=initial;bool ok=true;
        for(unsigned k=0;k<3;++k){
            const auto& e=events[order[k]];
            for(unsigned l=k+1;l<3;++l)
                if(enforce_order&&events[order[l]].end<e.begin)ok=false;
            if(oracle(word,e.slot)!=e.result)ok=false;
        }
        if(ok&&word==final)return true;
    }while(std::next_permutation(order.begin(),order.end()));
    return false;
}
void phased(unsigned first){
    std::atomic<W> word{initial};std::atomic<unsigned> clock{0};
    std::array<Event,3> events{};
    auto call=[&](unsigned id,unsigned slot){
        events[id].slot=slot;events[id].begin=clock.fetch_add(1);
        events[id].result=settle(word,slot);events[id].end=clock.fetch_add(1);
    };
    std::thread one([&]{call(0,first);});one.join();
    std::barrier gate(2);
    std::thread two([&]{gate.arrive_and_wait();call(1,first);});
    std::thread three([&]{gate.arrive_and_wait();call(2,1-first);});
    two.join();three.join();
    need(events[0].end<events[1].begin&&events[0].end<events[2].begin,"missing precedence edges");
    need(check(events,word.load()),"nonlinearizable phased history");
    need(word.load()==version,"incorrect final state");
    auto wrong=events;std::swap(wrong[0].result,wrong[1].result);
    need(check(wrong,word.load(),false),"precedence mutant lacks counterexample");
    need(!check(wrong,word.load()),"precedence violation survived");
}
void forced(bool mutant){
    std::atomic<W> word{initial};
    std::barrier observed(2),first_done(2);
    std::thread first([&]{observed.arrive_and_wait();need(settle(word,0),"first settlement");first_done.arrive_and_wait();});
    std::thread second([&]{
        W old=word.load(std::memory_order_acquire),desired=old&~W{2};
        observed.arrive_and_wait();first_done.arrive_and_wait();
        need(!word.compare_exchange_strong(old,desired,std::memory_order_acq_rel,std::memory_order_acquire),"stale CAS unexpectedly succeeded");
        need((old&~W{3})==version,"version changed");
        if(!mutant)desired=old&~W{2};
        need(word.compare_exchange_strong(old,desired,std::memory_order_acq_rel,std::memory_order_acquire),"forced retry failed");
    });
    first.join();second.join();
    need(word.load()==(mutant?(version|1):version),"forced retry outcome mismatch");
    // Correct recomputation leaves no live debt. Reusing a stale desired word
    // resurrects the already settled first slot, despite matching version.
}
int main(){
    try{
        for(unsigned i=0;i<256;++i)phased(i%2);
        for(unsigned i=0;i<64;++i){forced(false);forced(true);}
        std::cout<<"PHASED_CAS_PASS histories=256 operations=768 precedence_controls=256 forced_good=64 forced_stale_detected=64\n";
    }catch(const std::exception& e){std::cerr<<e.what()<<'\n';return 1;}
}
