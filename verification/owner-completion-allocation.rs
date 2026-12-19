// Standalone process: count Rust global allocator entry points, not OS/libc allocation.
// No concurrent threads, startup, waiting, or exceptional-path guarantee.
#[allow(dead_code)]
#[path="../src/owner_completion_pump.rs"]
mod pump;
use pump::{OwnerCompletionPump,Outcome};
use std::alloc::{GlobalAlloc,Layout,System};
use std::sync::atomic::{AtomicUsize,Ordering::Relaxed};
use std::time::Duration;
use std::hint::black_box;
struct Counting;
static CALLS:AtomicUsize=AtomicUsize::new(0);
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self,l:Layout)->*mut u8 {
        CALLS.fetch_add(1,Relaxed); unsafe{System.alloc(l)}
    }
    unsafe fn alloc_zeroed(&self,l:Layout)->*mut u8 {
        CALLS.fetch_add(1,Relaxed); unsafe{System.alloc_zeroed(l)}
    }
    unsafe fn realloc(&self,p:*mut u8,l:Layout,n:usize)->*mut u8 {
        CALLS.fetch_add(1,Relaxed); unsafe{System.realloc(p,l,n)}
    }
    unsafe fn dealloc(&self,p:*mut u8,l:Layout){unsafe{System.dealloc(p,l)}}
}
#[global_allocator] static ALLOC:Counting=Counting;
fn batch(p:&OwnerCompletionPump,n:u64){
    for i in 0..n{
        let t=p.reserve().unwrap().unwrap();
        let copy=t.clone();
        assert!(p.complete(&t,i).unwrap());
        assert_eq!(p.run_one(Duration::ZERO,|v|assert_eq!(v,i)).unwrap(),Outcome::Ran);
        let next=p.reserve().unwrap().unwrap();
        assert!(!p.complete(&copy,0).unwrap());
        assert!(!p.cancel(&copy).unwrap());
        assert!(p.cancel(&next).unwrap());
        assert!(!p.cancel(&next).unwrap());
    }
}
fn main(){
    let before=CALLS.load(Relaxed);
    let control=black_box(Box::new(black_box(123u64)));
    assert_eq!(*control,123);
    assert!(CALLS.load(Relaxed)>before);
    drop(control);
    let p=OwnerCompletionPump::new(1).unwrap();
    batch(&p,32768);
    let before=CALLS.load(Relaxed);
    batch(&p,65536);
    let delta=CALLS.load(Relaxed)-before;
    assert_eq!(delta,0);
    p.seal().unwrap();
    assert_eq!(p.run_one(Duration::ZERO,|_|panic!("extra")).unwrap(),Outcome::Drained);
    println!("RUST_OWNER_ALLOC_PASS reservations=131072 completions=65536 cancellations=65536 allocator_calls={delta} control=1");
}
