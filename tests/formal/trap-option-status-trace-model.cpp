#include <array>
#include <cstdint>
#include <iostream>
#include <cstdlib>
struct Input { bool conditional, condition, first_some, second_some, wants_ok, cond_fault, first_fault, second_fault, yes_fault, no_fault; std::uint64_t yes, no; };
struct Outcome { unsigned fault{}; std::uint64_t value{}; unsigned condition_count{}, first_count{}, second_count{}, yes_count{}, no_count{}; bool operator==(const Outcome&) const = default; };
// Reference: initialize an explicit logical Option before consuming its tag.
Outcome reference(const Input& i) {
  Outcome r; bool first=true;
  if(i.conditional) { ++r.condition_count; if(i.cond_fault){r.fault=1;return r;} first=i.condition; }
  bool present = first?i.first_some:i.second_some;
  if(present) { if(first) ++r.first_count; else ++r.second_count; if(first?i.first_fault:i.second_fault){r.fault=2;return r;} }
  bool ok=present==i.wants_ok;
  if(ok) { ++r.yes_count; if(i.yes_fault)r.fault=3;else r.value=i.yes; }
  else { ++r.no_count; if(i.no_fault)r.fault=3;else r.value=i.no; }
  return r;
}
// Candidate: branch-specific sequence, no materialized logical Option or Result.
Outcome lowered(const Input& i) {
  Outcome r;
  auto branch = [&](bool first, bool some, bool fault) {
    if(some) { (first?r.first_count:r.second_count)++; if(fault){r.fault=2;return;} }
    if(some==i.wants_ok) { ++r.yes_count; if(i.yes_fault)r.fault=3;else r.value=i.yes; }
    else { ++r.no_count; if(i.no_fault)r.fault=3;else r.value=i.no; }
  };
  if(!i.conditional){branch(true,i.first_some,i.first_fault);return r;}
  ++r.condition_count;
  if(i.cond_fault){r.fault=1;return r;}
  if(i.condition) branch(true,i.first_some,i.first_fault); else branch(false,i.second_some,i.second_fault);
  return r;
}
int main(){
  constexpr std::array<std::uint64_t,8> values{0,1,42,UINT64_MAX,1ULL<<63,(1ULL<<63)-1,0xffffffffULL,0x100000000ULL};
  unsigned count=0, faults=0;
  for(unsigned m=0;m<1024;++m)for(auto y:values)for(auto n:values){
    auto bit=[&](unsigned b){return bool(m&(1u<<b));};
    Input i{bit(0),bit(1),bit(2),bit(3),bit(4),bit(5),bit(6),bit(7),bit(8),bit(9),y,n};
    const auto a=reference(i), b=lowered(i);
    if(!(a==b)){std::cerr<<"mismatch at "<<count<<'\n';std::abort();}
    if(b.condition_count>1||b.first_count+b.second_count>1||b.yes_count+b.no_count>1){std::abort();}
    ++count;faults+=b.fault!=0;
  }
  std::cout<<"trace comparisons="<<count<<" terminal outcomes="<<faults<<" failures=0\n";
}
