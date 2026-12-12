// Standalone serialized authority reference; not the production scheduler.
// Caller must supply a unique non-reused owner ID for each distinct task.
#include <array>
#include <barrier>
#include <cstdint>
#include <iostream>
#include <limits>
#include <mutex>
#include <optional>
#include <stdexcept>
#include <thread>
using U = std::uint64_t;
constexpr U GM = (U(1)<<61)-1, TM = std::numeric_limits<U>::max();
void check(bool b) { if (!b) throw std::runtime_error("borrow invariant"); }
enum Mode { Free, Shared, Exclusive };
enum Phase { Active, Closing, Terminal };
struct Lease { U owner, generation, ticket; unsigned slot; Mode mode; };
struct Slot { U ticket=0; Mode mode=Free; };
class Task {
    mutable std::mutex mu;
    const U owner;
    U generation, drops=0;
    Phase phase=Active;
    std::array<Slot,2> slots{};
    struct Resource { U value=0; U& drops; explicit Resource(U& d):drops(d){} ~Resource(){++drops;} };
    std::optional<Resource> resource;
    bool valid(const Lease& l) const {
        return l.owner==owner && l.slot<slots.size() && l.generation==generation && l.mode!=Free &&
            slots[l.slot].mode==l.mode && slots[l.slot].ticket==l.ticket;
    }
    void drain(){ if(phase==Closing && slots[0].mode==Free && slots[1].mode==Free){resource.reset();phase=Terminal;} }
public:
    explicit Task(U g=1,U ticket=0,U owner_id=1):owner(owner_id),generation(g){check(owner>0&&g>0&&g<=GM);slots[0].ticket=ticket;resource.emplace(drops);}
    std::optional<Lease> acquire(U g,unsigned i,Mode m){
        std::lock_guard lock(mu);
        if(g!=generation||phase!=Active||i>=slots.size()||(m!=Shared&&m!=Exclusive))return {};
        auto& s=slots[i];const auto other=slots[1-i].mode;
        if(s.mode!=Free||s.ticket==TM||other==Exclusive||(m==Exclusive&&other!=Free))return {};
        s.mode=m;return Lease{owner,g,++s.ticket,i,m};
    }
    bool release(const Lease& l){std::lock_guard lock(mu);if(!valid(l))return false;slots[l.slot].mode=Free;drain();return true;}
    std::optional<U> read(const Lease& l) const {std::lock_guard lock(mu);if(!valid(l)||!resource)return {};return resource->value;}
    bool write(const Lease& l,U v){std::lock_guard lock(mu);if(!valid(l)||l.mode!=Exclusive||!resource)return false;resource->value=v;return true;}
    bool close(U g){std::lock_guard lock(mu);if(g!=generation||phase!=Active)return false;phase=Closing;drain();return true;}
    bool recycle(U g){std::lock_guard lock(mu);if(g!=generation||phase!=Terminal||g==GM)return false;check(!resource);++generation;slots={};resource.emplace(drops);phase=Active;return true;}
    U destroyed() const {std::lock_guard lock(mu);return drops;}
};
int main(){
    unsigned controlled=0,races=0;
    {Task t;auto a=t.acquire(1,0,Shared);auto b=t.acquire(1,1,Shared);check(a&&b&&!t.write(*a,9));check(t.close(1)&&!t.acquire(1,0,Shared)&&!t.recycle(1)&&t.destroyed()==0);check(t.release(*a)&&!t.release(*a)&&t.destroyed()==0);check(t.read(*b)==0&&t.release(*b)&&t.destroyed()==1);check(t.recycle(1)&&!t.read(*b)&&!t.release(*b));check(t.close(2)&&t.destroyed()==2);++controlled;}
    {Task t;auto a=t.acquire(1,0,Exclusive);check(a&&t.write(*a,42)&&!t.acquire(1,1,Shared));check(t.release(*a));auto b=t.acquire(1,0,Exclusive);check(b&&b->ticket>a->ticket&&!t.release(*a)&&!t.write(*a,17)&&t.read(*b)==42);check(t.release(*b)&&t.close(1)&&t.destroyed()==1);++controlled;}
    {Task t(GM,TM-1);auto a=t.acquire(GM,0,Shared);check(a&&a->ticket==TM&&t.release(*a)&&!t.acquire(GM,0,Shared));check(t.close(GM)&&!t.recycle(GM)&&t.destroyed()==1);++controlled;}
    {Task a(1,0,1),b(1,0,2);auto x=a.acquire(1,0,Exclusive);auto y=b.acquire(1,0,Exclusive);check(x&&y&&x->ticket==y->ticket&&!b.read(*x)&&!b.write(*x,99)&&!b.release(*x));check(b.write(*y,42)&&b.read(*y)==42&&b.release(*y)&&a.release(*x));check(a.close(1)&&b.close(1)&&a.destroyed()==1&&b.destroyed()==1);++controlled;}
    for(unsigned k=0;k<256;++k){
        {Task t;std::barrier gate(3);std::optional<Lease> a;bool closed=false;
         std::thread x([&]{gate.arrive_and_wait();a=t.acquire(1,0,Shared);});std::thread y([&]{gate.arrive_and_wait();closed=t.close(1);});gate.arrive_and_wait();x.join();y.join();check(closed);
         if(a){check(t.destroyed()==0&&!t.recycle(1)&&t.read(*a)==0&&t.release(*a));}check(t.destroyed()==1&&t.recycle(1));if(a)check(!t.release(*a));check(t.close(2)&&t.destroyed()==2);++races;}
        {Task t;std::barrier gate(3);std::optional<Lease> a,b;
         std::thread x([&]{gate.arrive_and_wait();a=t.acquire(1,0,Exclusive);});std::thread y([&]{gate.arrive_and_wait();b=t.acquire(1,1,Shared);});gate.arrive_and_wait();x.join();y.join();check(bool(a)!=bool(b));if(a)check(t.write(*a,42)&&t.release(*a));if(b)check(!t.write(*b,42)&&t.release(*b));check(t.close(1)&&t.destroyed()==1);++races;}
        {Task t;auto a=t.acquire(1,0,Shared);auto b=t.acquire(1,1,Shared);check(a&&b&&t.close(1));std::barrier gate(3);bool xok=false,yok=false;
         std::thread x([&]{gate.arrive_and_wait();xok=t.release(*a);});std::thread y([&]{gate.arrive_and_wait();yok=t.release(*b);});gate.arrive_and_wait();x.join();y.join();check(xok&&yok&&t.destroyed()==1&&t.recycle(1));check(!t.release(*a)&&!t.release(*b)&&t.close(2)&&t.destroyed()==2);++races;}
    }
    std::cout<<"BORROW_NATIVE_PASS races="<<races<<" controlled="<<controlled<<" mutex_serialized=1\n";
}
