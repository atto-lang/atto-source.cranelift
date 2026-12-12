// Standalone reference: 61-bit generation + 3-bit phase, not Atto runtime.
// Only terminal winner accesses resource during closing; only recycle winner
// initializes it. A generation-checked atomic result reader is provided.
// No concurrent borrow API or claim about the actual Atto scheduler.
#include <atomic>
#include <barrier>
#include <cstdint>
#include <iostream>
#include <optional>
#include <stdexcept>
#include <thread>
using U=std::uint64_t;
constexpr U MAX=(U(1)<<61)-1;
enum Phase:U { Active, Suspended, ClosingComplete, ClosingCancel, Completed, Cancelled, Initializing };
constexpr U pack(U g,Phase p){return (g<<3)|U(p);}
constexpr U gen(U s){return s>>3;}
constexpr Phase phase(U s){return Phase(s&7);}
constexpr bool terminal(Phase p){return p==Completed||p==Cancelled;}
void require(bool ok,const char* msg){if(!ok)throw std::runtime_error(msg);}
struct Gate {
    std::atomic<bool> entered{false}, proceed{false};
    void pause(){entered.store(true);entered.notify_all();proceed.wait(false);}
    void wait(){entered.wait(false);}
    void open(){proceed.store(true);proceed.notify_all();}
};
struct Resource {
    U g; std::atomic<U>& drops;
    Resource(U generation,std::atomic<U>& d) noexcept:g(generation),drops(d){}
    ~Resource(){drops.fetch_add(1);}
    Resource(const Resource&)=delete;
};
class Task {
    std::atomic<U> state;
    std::atomic<U> drops{0}, publications{0}, result{0};
    std::optional<Resource> resource;
public:
    explicit Task(U g):state(pack(g,Active)){require(g>0&&g<=MAX,"generation");resource.emplace(g,drops);}
    U snapshot() const {return state.load(std::memory_order_acquire);}
    U drop_count() const {return drops.load();}
    U publication_count() const {return publications.load();}
    U result_after_join() const {return result.load();}
    // A release result write from a later generation synchronizes with the
    // reader's acquire load, making that generation's earlier state CAS
    // happen-before the final state check. No generation wrap is permitted.
    std::optional<U> read_result(U token,Gate* gate=nullptr) const {
        if(token==0||token>MAX)return std::nullopt;
        U expected=pack(token,Completed);
        if(state.load(std::memory_order_acquire)!=expected)return std::nullopt;
        if(gate)gate->pause();
        U v=result.load(std::memory_order_acquire);
        if(state.load(std::memory_order_acquire)!=expected)return std::nullopt;
        return v;
    }
    bool lock_free() const {return state.is_lock_free();}
private:
    bool transition(U token,Phase from,Phase to){
        U expected=pack(token,from);
        if(token==0||token>MAX)return false;
        return state.compare_exchange_strong(expected,pack(token,to),std::memory_order_acq_rel,std::memory_order_acquire);
    }
public:
    bool suspend(U t){return transition(t,Active,Suspended);}
    bool resume(U t){return transition(t,Suspended,Active);}
    bool finish(U token,bool success,Gate* gate=nullptr){
        if(token==0||token>MAX)return false;
        U old=state.load(std::memory_order_acquire);
        Phase closing=success?ClosingComplete:ClosingCancel;
        for(;;){
            if(gen(old)!=token||!(phase(old)==Active||(!success&&phase(old)==Suspended)))return false;
            if(state.compare_exchange_weak(old,pack(token,closing),std::memory_order_acq_rel,std::memory_order_acquire))break;
        }
        if(gate)gate->pause();
        require(resource.has_value()&&resource->g==token,"wrong generation cleanup");
        resource.reset(); // actual destructor, before terminal becomes visible
        if(success){result.store(token,std::memory_order_release);publications.fetch_add(1);}
        state.store(pack(token,success?Completed:Cancelled),std::memory_order_release);
        return true;
    }
    bool recycle(U token,Gate* gate=nullptr){
        if(token==0||token>=MAX)return false;
        U old=state.load(std::memory_order_acquire);
        for(;;){
            if(gen(old)!=token||!terminal(phase(old)))return false;
            if(state.compare_exchange_weak(old,pack(token+1,Initializing),std::memory_order_acq_rel,std::memory_order_acquire))break;
        }
        if(gate)gate->pause();
        require(!resource.has_value(),"recycle before cleanup");
        result.store(0,std::memory_order_release);
        resource.emplace(token+1,drops); // noexcept construction
        state.store(pack(token+1,Active),std::memory_order_release);
        return true;
    }
};
int main(){
    unsigned gates=0,races=0,reader_gates=0,reader_races=0;
    // Deterministically pause the winner before destruction and before initialization.
    for(bool success:{false,true})for(U g:{U(1),MAX-1,MAX}){
        Task t(g);Gate cleanup;bool won=false;
        std::thread fin([&]{won=t.finish(g,success,&cleanup);});cleanup.wait();
        require(t.snapshot()==pack(g,success?ClosingComplete:ClosingCancel),"closing phase");
        require(t.drop_count()==0&&t.publication_count()==0,"premature side effect");
        require(!t.recycle(g)&&!t.finish(g,false)&&!t.resume(g)&&!t.suspend(g),"closing admitted competing action");
        cleanup.open();fin.join();
        require(won&&t.drop_count()==1&&t.publication_count()==U(success),"terminal effects");
        require(t.result_after_join()==(success?g:0),"publication value");
        if(g==MAX){require(!t.recycle(g)&&t.snapshot()==pack(g,success?Completed:Cancelled),"exhaustion");}
        else {
            Gate init;bool recycled=false;std::thread rec([&]{recycled=t.recycle(g,&init);});init.wait();
            require(t.snapshot()==pack(g+1,Initializing),"initializing phase");
            require(!t.finish(g+1,false)&&!t.finish(g+1,true)&&!t.suspend(g+1)&&!t.resume(g+1)&&!t.recycle(g+1),"initialization admitted action");
            require(!t.finish(g,false)&&!t.recycle(g),"stale handle admitted");
            init.open();rec.join();require(recycled&&t.snapshot()==pack(g+1,Active),"recycle");
            require(t.result_after_join()==0&&t.finish(g+1,false)&&t.drop_count()==2,"second lifetime");
        }
        ++gates;
    }
    for(unsigned i=0;i<512;++i){
        Task t(7);std::barrier start(3);bool a=false,b=false;
        std::thread x([&]{start.arrive_and_wait();a=t.finish(7,true);});
        std::thread y([&]{start.arrive_and_wait();b=t.finish(7,false);});
        start.arrive_and_wait();x.join();y.join();
        require(a!=b&&t.drop_count()==1&&t.publication_count()==U(a),"terminal race");
        require(t.snapshot()==pack(7,a?Completed:Cancelled),"terminal winner");
        ++races;
        std::barrier again(3);bool c=false,d=false;
        std::thread z([&]{again.arrive_and_wait();c=t.recycle(7);});
        std::thread w([&]{again.arrive_and_wait();d=t.recycle(7);});
        again.arrive_and_wait();z.join();w.join();
        require(c!=d&&t.snapshot()==pack(8,Active)&&t.drop_count()==1,"recycle race");
        require(!t.finish(7,false)&&t.finish(8,false)&&t.drop_count()==2,"new lifetime");
        ++races;
    }
    for(U g:{U(1),MAX-2})for(bool complete_next:{false,true}){
        Task t(g);require(!t.read_result(g),"active read");
        require(t.finish(g,true)&&t.read_result(g)==g,"completed read");
        Gate pause;std::optional<U> observed;
        std::thread reader([&]{observed=t.read_result(g,&pause);});pause.wait();
        require(t.recycle(g),"reader recycle");
        if(complete_next)require(t.finish(g+1,true),"next completion");
        pause.open();reader.join();
        require(!observed&&!t.read_result(g),"stale read after recycle");
        require(t.read_result(g+1)==(complete_next?std::optional<U>(g+1):std::nullopt),"next read");
        ++reader_gates;
    }
    for(unsigned i=0;i<512;++i){
        Task t(7);require(t.finish(7,true),"reader setup");
        std::barrier start(3);std::optional<U> observed;bool recycled=false;
        std::thread x([&]{start.arrive_and_wait();observed=t.read_result(7);});
        std::thread y([&]{start.arrive_and_wait();recycled=t.recycle(7);require(t.finish(8,true),"reader next finish");});
        start.arrive_and_wait();x.join();y.join();
        require(recycled&&(!observed||*observed==7),"cross-generation publication");
        require(!t.read_result(7)&&t.read_result(8)==8,"final reader state");
        ++reader_races;
    }
    Task t(1);std::cout<<"ATOMIC_CLEANUP_PASS gates="<<gates<<" races="<<races<<" lock_free="<<t.lock_free()<<" generation_bits=61 reader_gates="<<reader_gates<<" reader_races="<<reader_races<<"\n";
}
