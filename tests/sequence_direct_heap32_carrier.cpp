// Link the pinned shared slab carrier without editing it. Closed guest calls
// the actual exported entry point; external input and exhaustion use runner.
#define main shared_carrier_main
#define atto_sequence_run atto_test_dispatch
#include <sequence_direct_heap32_carrier.cpp>
#undef atto_sequence_run
#undef main
extern "C" int atto_sequence_run(std::int64_t);
extern "C" int atto_sequence_closed_main();
extern "C" void atto_sequence_print_i64(std::int64_t v){std::printf("%lld\n",static_cast<long long>(v));}
static bool closed=false;
extern "C" int atto_test_dispatch(std::int64_t i){return closed?atto_sequence_closed_main():atto_sequence_run(i);}
int main(int argc,char**argv){
 if(argc==1){closed=true;char dummy[]="0";char* args[]={argv[0],dummy,nullptr};return shared_carrier_main(2,args);}
 return shared_carrier_main(argc,argv);
}
