// Linux x86_64 GNU link-wrap observer for direct allocation calls from guest objects.
// Not a whole-process allocator interposer; libc internals are deliberately out of scope.
#include <cstddef>
#include <cstdlib>
#include <cstdio>
#include <new>
static bool active=false;
static unsigned long long hits=0;
static void hit(){ if(active) ++hits; }
extern "C" {
void* __real_malloc(std::size_t);
void* __real_calloc(std::size_t,std::size_t);
void* __real_realloc(void*,std::size_t);
void* __real_aligned_alloc(std::size_t,std::size_t);
int __real_posix_memalign(void**,std::size_t,std::size_t);
void* __wrap_malloc(std::size_t n){hit();return __real_malloc(n);}
void* __wrap_calloc(std::size_t a,std::size_t b){hit();return __real_calloc(a,b);}
void* __wrap_realloc(void* p,std::size_t n){hit();return __real_realloc(p,n);}
void* __wrap_aligned_alloc(std::size_t a,std::size_t n){hit();return __real_aligned_alloc(a,n);}
int __wrap_posix_memalign(void** p,std::size_t a,std::size_t n){hit();return __real_posix_memalign(p,a,n);}
void* __real__Znwm(std::size_t);
void* __real__Znam(std::size_t);
void* __real__ZnwmSt11align_val_t(std::size_t,std::align_val_t);
void* __real__ZnamSt11align_val_t(std::size_t,std::align_val_t);
void* __wrap__Znwm(std::size_t n){hit();return __real__Znwm(n);}
void* __wrap__Znam(std::size_t n){hit();return __real__Znam(n);}
void* __wrap__ZnwmSt11align_val_t(std::size_t n,std::align_val_t a){hit();return __real__ZnwmSt11align_val_t(n,a);}
void* __wrap__ZnamSt11align_val_t(std::size_t n,std::align_val_t a){hit();return __real__ZnamSt11align_val_t(n,a);}
}
int atto_guest_entry();
int main(int argc,char** argv){
  if(argc!=2)return 2;
  const unsigned long long expected=std::strtoull(argv[1],nullptr,10);
  active=true;
  const int status=atto_guest_entry();
  active=false;
  std::printf("DIRECT_ALLOC_CALLS=%llu\n",hits);
  return status==0&&hits==expected?0:1;
}
