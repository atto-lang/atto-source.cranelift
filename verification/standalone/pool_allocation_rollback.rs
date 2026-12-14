// HOST_ONLY: inject actual fallible allocation failures; track real allocation lifetimes.
#[path = "../../src/pool_retirement_registry_v1.rs"]
mod registry;
use registry::{Registry,Error};
use std::alloc::{GlobalAlloc,Layout,System};
use std::cell::Cell;
const EXTENT:usize=123457;
const SLOTS:usize=3;
#[derive(Clone,Copy)]
struct Track {
    armed:bool,left:usize,attempts:usize,live:usize,payload_live:usize,
    ptrs:[usize;16],sizes:[usize;16],
}
const EMPTY:Track=Track{armed:false,left:0,attempts:0,live:0,payload_live:0,ptrs:[0;16],sizes:[0;16]};
thread_local!{static TRACK:Cell<Track>=const{Cell::new(EMPTY)};}
struct Inject;
#[global_allocator] static ALLOC:Inject=Inject;
unsafe impl GlobalAlloc for Inject {
    unsafe fn alloc(&self,layout:Layout)->*mut u8{
        let fail=TRACK.try_with(|cell|{
            let mut t=cell.get();
            if !t.armed{return false;}
            t.attempts+=1;
            let fail=t.left==0;
            if fail{t.armed=false;}else{t.left-=1;}
            cell.set(t);fail
        }).unwrap_or(false);
        if fail{return std::ptr::null_mut();}
        let p=unsafe{System.alloc(layout)};
        if !p.is_null(){let _=TRACK.try_with(|cell|{
            let mut t=cell.get();
            if t.armed{
                if let Some(i)=t.ptrs.iter().position(|x|*x==0){
                    t.ptrs[i]=p as usize;t.sizes[i]=layout.size();t.live+=1;
                    if layout.size()==EXTENT{t.payload_live+=1;}
                }else{std::process::abort();}
                cell.set(t);
            }
        });}
        p
    }
    unsafe fn dealloc(&self,p:*mut u8,layout:Layout){
        let _=TRACK.try_with(|cell|{
            let mut t=cell.get();
            if let Some(i)=t.ptrs.iter().position(|x|*x==p as usize){
                if t.sizes[i]==EXTENT{t.payload_live-=1;}
                t.ptrs[i]=0;t.live-=1;cell.set(t);
            }
        });
        unsafe{System.dealloc(p,layout)}
    }
}
fn arm(n:usize){TRACK.with(|cell|{let old=cell.get();assert!(!old.armed&&old.live==0);cell.set(Track{armed:true,left:n,..EMPTY});});}
fn disarm()->Track{TRACK.with(|cell|{let mut t=cell.get();t.armed=false;cell.set(t);t})}
fn snapshot()->Track{TRACK.with(Cell::get)}
#[test]
fn actual_partial_registration_rollback_and_retry(){
    let mut failures=0;
    for fail in 0..4{
        {
            let r=Registry::new_with_physical_capacity(2,EXTENT*SLOTS+8,5,EXTENT*SLOTS+8,1).unwrap();
            let peer=r.register(1,8).unwrap();let h=r.begin_handler().unwrap();
            let mut peer_work=r.launch(&peer,&h).unwrap();peer_work.run(|b|b[0]=73).unwrap();
            let t=r.enroll_physical().unwrap().unwrap();
            assert!(r.cancel_physical(&t).unwrap());
            assert_eq!(r.physical_snapshot().unwrap().cancelled,1);
            arm(fail);
            let rejected=r.register(SLOTS,EXTENT);
            let state=disarm();
            assert!(matches!(rejected,Err(Error::Allocation)));
            assert_eq!((state.attempts,state.live,state.payload_live),(fail+1,0,0));
            let s=r.snapshot().unwrap();
            assert_eq!((s.pools.len(),s.reserved_bytes,s.work,s.io_bytes,s.pools[0].leased),(1,8,1,8,1));
            failures+=1;
            arm(16);
            let p=r.register(SLOTS,EXTENT);
            let state=disarm();
            let p=p.unwrap();
            assert_eq!((state.attempts,state.live,state.payload_live),(4,4,3));
            let mut w=r.launch(&p,&h).unwrap();
            w.run(|b|{assert_eq!(b.len(),EXTENT);assert!(b.iter().all(|x|*x==0));b[0]=19;}).unwrap();
            assert!(r.close().unwrap());r.finish_handler(&h).unwrap();
            assert!(!r.try_retire().unwrap());assert_eq!(snapshot().payload_live,3);
            peer_work.settle(|b,e|assert!(e.is_ok()&&b[0]==73)).unwrap().unwrap();
            assert!(!r.try_retire().unwrap());assert_eq!(snapshot().payload_live,3);
            w.settle(|b,e|{
                assert!(e.is_ok()&&b[0]==19);assert!(!r.try_retire().unwrap());assert_eq!(snapshot().payload_live,3);
            }).unwrap().unwrap();
            assert!(!r.try_retire().unwrap());assert_eq!(snapshot().payload_live,0);
            assert!(r.settle_physical(&t).unwrap());assert!(!r.quarantine_physical(&t).unwrap());assert!(r.try_retire().unwrap());
            assert!(r.try_retire().unwrap());
        }
        assert_eq!((snapshot().live,snapshot().payload_live),(0,0));
    }
    assert_eq!(failures,4);
    let q=Registry::new_with_physical_capacity(1,8,2,8,1).unwrap();
    let ticket=q.enroll_physical().unwrap().unwrap();
    assert!(q.quarantine_physical(&ticket).unwrap());
    let state=q.physical_snapshot().unwrap();
    assert!(state.failed&&state.quarantine==1);
    assert!(q.close().unwrap()&&!q.try_retire().unwrap());
    println!("RUST_POOL_ALLOC_ROLLBACK_PASS registration_failpoints=4 reclaimed_payloads=12 physical_debt_fenced=4");
}
