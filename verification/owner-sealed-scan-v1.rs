//! HOST_ONLY: actual cross-thread sealed snapshot scan, not a joint snapshot.
#[path = "../src/owner_completion_pump.rs"]
mod owner_completion_pump;
use owner_completion_pump::{OwnerCompletionPump as Pump, Outcome};
use std::{panic::{catch_unwind, AssertUnwindSafe, panic_any},sync::{Arc,mpsc},thread,time::Duration};
fn rank(p:&Pump)->usize{
    let s=p.resource_snapshot().unwrap();
    assert!(s.sealed&&s.running<=1);
    assert_eq!(s.capacity,s.free+s.reserved+s.ready+s.running+s.retired);
    let r=3*s.reserved+2*s.ready+s.running;
    assert_eq!(s.drained,r==0);r
}
#[derive(Debug)]
struct Fault;
fn outcome(result:std::thread::Result<Outcome>, fault:bool){
    match result{
        Ok(o)=>{assert!(!fault);assert_eq!(o,Outcome::Ran);}
        Err(e)=>assert!(fault&&e.is::<Fault>()),
    }
}
#[test]
fn conservative_sealed_scan(){
    let (mut cases,mut conservative,mut active)=(0,0,0);
    for mode in 0..8{for _ in 0..32{
        let a=Pump::new(2).unwrap();
        let (made,created)=mpsc::channel();
        let (start,go)=mpsc::channel();
        let (entered,inside)=mpsc::channel();
        let (release,finish)=mpsc::channel();
        let worker=thread::spawn(move||{
            let b=Arc::new(Pump::new(2).unwrap());
            made.send(b.clone()).unwrap();go.recv().unwrap();
            outcome(catch_unwind(AssertUnwindSafe(||b.run_one(Duration::ZERO,|v|{
                assert_eq!(v,7);assert_eq!(rank(&b),1);
                entered.send(()).unwrap();finish.recv().unwrap();
                assert_eq!(rank(&b),1);
                if mode&2!=0{panic_any(Fault);}
            }).unwrap())),mode&2!=0);
            assert_eq!(rank(&b),0);
        });
        let b=created.recv().unwrap();
        let (x,xc,y,yc)=(a.reserve().unwrap().unwrap(),a.reserve().unwrap().unwrap(),
            b.reserve().unwrap().unwrap(),b.reserve().unwrap().unwrap());
        a.seal().unwrap();b.seal().unwrap();
        let old=rank(&a)+rank(&b);assert_eq!(old,12);
        assert!(a.cancel(&xc).unwrap()&&b.cancel(&yc).unwrap()&&a.complete(&x,42).unwrap()&&b.complete(&y,7).unwrap());
        let first=if mode&4!=0{rank(&b)}else{rank(&a)};
        assert_eq!(first,2);
        start.send(()).unwrap();inside.recv().unwrap();
        let mut sampled=0;
        outcome(catch_unwind(AssertUnwindSafe(||a.run_one(Duration::ZERO,|v|{
            assert_eq!(v,42);assert_eq!((rank(&a),rank(&b)),(1,1));
            let second=if mode&4!=0{rank(&a)}else{rank(&b)};
            assert_eq!(second,1);active+=1;sampled=first+second;
            assert_eq!(sampled,3);assert!(sampled<=old);
            assert_eq!(rank(&a)+rank(&b),2);
            assert!(a.reserve().unwrap().is_none()&&b.reserve().unwrap().is_none());
            assert!(!a.cancel(&x).unwrap()&&!b.cancel(&y).unwrap());
            release.send(()).unwrap();
            if mode&1!=0{panic_any(Fault);}
        }).unwrap())),mode&1!=0);
        worker.join().unwrap();
        let final_rank=rank(&a)+rank(&b);
        assert_eq!(final_rank,0);assert!(final_rank<sampled);
        assert!(a.sealed_and_drained().unwrap()&&b.sealed_and_drained().unwrap());
        assert_eq!(a.resource_snapshot().unwrap().free,2);
        assert_eq!(b.resource_snapshot().unwrap().free,2);
        assert!(!a.complete(&x,99).unwrap()&&!b.complete(&y,99).unwrap());
        cases+=1;conservative+=1;
    }}
    assert_eq!((cases,conservative,active),(256,256,256));
    println!("SEALED_SCAN_PASS cases={cases} conservative={conservative} active={active} guest=no");
}
