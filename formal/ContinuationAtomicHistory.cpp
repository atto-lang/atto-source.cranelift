// Standalone executable reference, not a production Atto runtime.
// Two slots, bounded generations/version, seq_cst atomic word, fixed capacity.
// Exhaustive small-profile transition refinement plus real three-thread histories.
#include <algorithm>
#include <array>
#include <atomic>
#include <barrier>
#include <cstdint>
#include <iostream>
#include <stdexcept>
#include <thread>
#include <vector>

using Word = std::uint64_t;
struct Profile { unsigned cap, gmax, vmax; };
struct State {
    std::array<unsigned,2> p{}, g{};
    unsigned v{};
    bool closed{};
    bool operator==(const State&) const = default;
};
struct Request { unsigned op, slot, token; };
enum class Mut { none, capacity, token, version_only };
constexpr Word GM=(Word{1}<<15)-1, VM=(Word{1}<<29)-1;
constexpr std::array<unsigned,2> GS{4,19};
constexpr Word CLOSED=Word{1}<<63;
Word pack(const State& s) {
    return Word(s.p[0]) | (Word(s.p[1])<<2) |
      (Word(s.g[0])<<4) | (Word(s.g[1])<<19) |
      (Word(s.v)<<34) | (s.closed?CLOSED:0);
}
State unpack(Word w) {
    return {{{unsigned(w&3),unsigned((w>>2)&3)}},
      {{unsigned((w>>4)&GM),unsigned((w>>19)&GM)}},
      unsigned((w>>34)&VM),bool(w&CLOSED)};
}
unsigned occupancy(const State& s) {
    unsigned n=0;
    for(auto p:s.p) if(p==1||p==2) ++n;
    return n;
}
bool valid(const State& s, Profile f) {
    if(s.v>f.vmax||occupancy(s)>f.cap) return false;
    for(unsigned i=0;i<2;++i) {
        if(s.p[i]>3||s.g[i]>f.gmax) return false;
        if(s.p[i]==0&&s.g[i]==f.gmax) return false;
        if((s.p[i]==1||s.p[i]==2)&&s.g[i]==0) return false;
        if(s.p[i]==3&&s.g[i]!=f.gmax) return false;
    }
    return true;
}
// Sequential oracle: decoded state, no packed updates or CAS.
bool oracle(State& s, Profile f, Request r) {
    if(r.slot>=2) return false;
    auto i=r.slot;
    switch(r.op) {
        case 0:
            if(s.closed||s.v==f.vmax||occupancy(s)>=f.cap||s.p[i]!=0) return false;
            ++s.g[i]; s.p[i]=1; break;
        case 1:
            if(s.p[i]!=1||s.g[i]!=r.token) return false;
            s.p[i]=2; break;
        case 2:
            if(s.p[i]!=2||s.g[i]!=r.token) return false;
            s.p[i]=(s.g[i]==f.gmax?3:0); break;
        case 3:
            if(s.closed) return false;
            s.closed=true; break;
        default: return false;
    }
    if(s.v<f.vmax) ++s.v;
    return true;
}
// Independent packed-word candidate: field operations, no oracle calls.
struct Prepared { bool ok; Word next; };
Prepared prepare(Word w, Profile f, Request r, Mut m) {
    if(r.slot>=2) return {false,w};
    unsigned shift=2*r.slot, gs=GS[r.slot];
    unsigned p=unsigned((w>>shift)&3), g=unsigned((w>>gs)&GM);
    unsigned v=unsigned((w>>34)&VM);
    unsigned peer=unsigned((w>>(2*(1-r.slot)))&3);
    unsigned busy=unsigned(p==1||p==2)+unsigned(peer==1||peer==2);
    Word next=w;
    unsigned np=p;
    switch(r.op) {
        case 0:
            if((w&CLOSED)||v>=f.vmax||p!=0||(m!=Mut::capacity&&busy>=f.cap)) return {false,w};
            np=1;
            next=(next&~(GM<<gs))|(Word(g+1)<<gs);
            break;
        case 1:
            if(p!=1||(m!=Mut::token&&g!=r.token)) return {false,w};
            np=2; break;
        case 2:
            if(p!=2||(m!=Mut::token&&g!=r.token)) return {false,w};
            np=(g==f.gmax?3:0); break;
        case 3:
            if(w&CLOSED) return {false,w};
            next|=CLOSED; break;
        default: return {false,w};
    }
    next=(next&~(Word{3}<<shift))|(Word(np)<<shift);
    if(v<f.vmax) next=(next&~(VM<<34))|(Word(v+1)<<34);
    return {true,next};
}
bool execute(std::atomic<Word>& word, Profile f, Request r, Mut m,
             std::barrier<>* start=nullptr) {
    Word observed=word.load();
    Prepared p=prepare(observed,f,r,m);
    if(start) start->arrive_and_wait(); // all first observations precede all commits
    for(;;) {
        if(!p.ok) return false; // linearizes at the coherent observation
        Word old=observed;
        if(word.compare_exchange_strong(observed,p.next)) return true;
        // Deliberately defective variant: reuse stale desired word when only
        // the saturated version matches. The real reference always recomputes.
        if(m==Mut::version_only&&((old>>34)&VM)==((observed>>34)&VM)) {
            if(word.compare_exchange_strong(observed,p.next)) return true;
        }
        p=prepare(observed,f,r,m);
    }
}
std::vector<State> states(Profile f) {
    std::vector<State> out;
    for(unsigned a=0;a<4;++a) for(unsigned b=0;b<4;++b)
      for(unsigned ga=0;ga<=f.gmax;++ga) for(unsigned gb=0;gb<=f.gmax;++gb)
       for(unsigned v=0;v<=f.vmax;++v) for(unsigned c=0;c<2;++c) {
        State s{{a,b},{ga,gb},v,bool(c)};
        if(valid(s,f)) out.push_back(s);
    }
    return out;
}
std::vector<Request> requests(Profile f) {
    std::vector<Request> out;
    for(unsigned op=0;op<5;++op) for(unsigned slot=0;slot<3;++slot)
      for(unsigned tok=0;tok<=f.gmax+1;++tok) out.push_back({op,slot,tok});
    return out;
}
bool transition_check(State initial, Profile f, Request r, Mut m) {
    State expected=initial;
    bool ok=oracle(expected,f,r);
    Word w=pack(initial);
    if(unpack(w)!=initial) throw std::runtime_error("encoding");
    auto p=prepare(w,f,r,m);
    std::atomic<Word> actual{w};
    bool result=execute(actual,f,r,m);
    return ok==p.ok&&p.next==pack(expected)&&result==ok&&
      actual.load()==pack(expected)&&valid(unpack(actual.load()),f);
}
struct Event { unsigned begin{},end{}; bool result{}; };
bool history(State initial, Profile f, std::array<Request,3> rs, Mut m) {
    std::atomic<Word> word{pack(initial)};
    std::atomic<unsigned> clock{0};
    std::array<Event,3> ev{};
    std::barrier start(3);
    std::array<std::thread,3> threads;
    for(unsigned i=0;i<3;++i) threads[i]=std::thread([&,i]{
        ev[i].begin=clock.fetch_add(1);
        ev[i].result=execute(word,f,rs[i],m,&start);
        ev[i].end=clock.fetch_add(1);
    });
    for(auto& t:threads) t.join();
    std::array<unsigned,3> order{0,1,2};
    do {
        State s=initial;
        bool matches=true;
        for(unsigned k=0;k<3;++k) {
            auto i=order[k];
            for(unsigned l=k+1;l<3;++l)
                if(ev[order[l]].end<ev[i].begin) matches=false;
            if(oracle(s,f,rs[i])!=ev[i].result) matches=false;
        }
        if(matches&&pack(s)==word.load()) return true;
    } while(std::next_permutation(order.begin(),order.end()));
    return false;
}
int main() {
    try {
        unsigned transitions=0, state_count=0, histories=0;
        for(unsigned cap=0;cap<=2;++cap)
          for(unsigned gm=1;gm<=2;++gm) for(unsigned vm=1;vm<=2;++vm) {
            Profile f{cap,gm,vm};
            for(const State& s:states(f)) {
                ++state_count;
                for(auto r:requests(f)) {
                    if(!transition_check(s,f,r,Mut::none)) throw std::runtime_error("transition mismatch");
                    ++transitions;
                }
            }
        }
        // Full-width boundaries without enumerating billions of states.
        Profile full{2,unsigned(GM),unsigned(VM)};
        for(State s:std::array<State,3>{
          State{{0,0},{unsigned(GM)-1,0},unsigned(VM)-1,false},
          State{{2,2},{unsigned(GM),unsigned(GM)},unsigned(VM),false},
          State{{3,3},{unsigned(GM),unsigned(GM)},unsigned(VM),true}}) {
            for(Request r:std::array<Request,6>{{{0,0,0},{1,0,unsigned(GM)},
                {2,0,unsigned(GM)},{2,1,unsigned(GM)},{3,0,0},{2,0,unsigned(GM)-1}}}) {
                if(!transition_check(s,full,r,Mut::none)) throw std::runtime_error("full-width mismatch");
                ++transitions;
            }
        }
        Profile one{1,2,2}, two{2,2,2};
        State empty{{0,0},{0,0},0,false}, retired{{2,2},{1,1},2,false};
        State live{{1,0},{1,0},1,false}, final{{2,0},{2,0},2,false};
        const std::array<std::array<Request,3>,5> scenarios{{
          {{{0,0,0},{0,1,0},{3,0,0}}},
          {{{2,0,1},{2,1,1},{2,0,1}}},
          {{{1,0,1},{2,0,1},{3,0,0}}},
          {{{2,0,2},{2,0,1},{0,0,0}}},
          {{{0,1,0},{1,0,1},{3,0,0}}}
        }};
        const std::array<State,5> initials{empty,retired,live,final,live};
        const std::array<Profile,5> profiles{one,two,two,two,two};
        for(unsigned round=0;round<128;++round) for(unsigned i=0;i<5;++i) {
            if(!history(initials[i],profiles[i],scenarios[i],Mut::none))
                throw std::runtime_error("nonlinearizable history");
            ++histories;
        }
        State fullOne{{1,0},{1,0},0,false};
        if(transition_check(fullOne,one,{0,1,0},Mut::capacity))
            throw std::runtime_error("capacity mutant survived");
        if(transition_check(live,two,{1,0,0},Mut::token))
            throw std::runtime_error("token mutant survived");
        if(history(retired,two,scenarios[1],Mut::version_only))
            throw std::runtime_error("version-only mutant survived");
        std::cout<<"ATOMIC_HISTORY_PASS states="<<state_count<<" transitions="<<transitions
                 <<" histories="<<histories<<" operations="<<histories*3<<" mutations=3\n";
        return 0;
    } catch(const std::exception& e) { std::cerr<<e.what()<<'\n'; return 1; }
}
