//! Model-check actual joined host registry methods with the Loom mutex.
//! Immutable token identity and retained owner std Arc refcounts are not modeled.
#[path="../../../src/pool_retirement_registry_v1.rs"]
mod registry;
use registry::{Registry,Error};
use loom::{sync::Arc,thread};

fn make()->Arc<Registry>{Arc::new(Registry::new_with_physical_capacity(1,8,3,8,2).unwrap())}

#[test]
fn logical_and_physical_returns_join_before_retirement(){
    loom::model(||{
        let r=make();let h=r.begin_handler().unwrap();let p=r.register(1,8).unwrap();
        let mut w=r.launch(&p,&h).unwrap();let t=r.enroll_physical().unwrap().unwrap();
        w.run(|b|b[0]=42).unwrap();r.finish_handler(&h).unwrap();r.close().unwrap();
        assert!(r.cancel_physical(&t).unwrap());assert!(!r.try_retire().unwrap());
        let a=r.clone();let b=r.clone();let x=t.clone();
        let worker=thread::spawn(move||{w.settle(|buf,o|{assert!(o.is_ok());assert_eq!(buf[0],42)}).unwrap().unwrap();a.try_retire().unwrap()});
        let physical=thread::spawn(move||{assert!(b.settle_physical(&x).unwrap());b.try_retire().unwrap()});
        let l=worker.join().unwrap();let p=physical.join().unwrap();assert!(l||p);
        assert!(r.try_retire().unwrap());let s=r.snapshot().unwrap();assert!(s.retired&&s.io_bytes==0&&s.pools[0].storage_bytes==0);
        assert!(!r.settle_physical(&t).unwrap());
    });
}
#[test]
fn seal_and_physical_admission_share_gate(){
    loom::model(||{
        let r=make();let a=r.clone();let b=r.clone();
        let x=thread::spawn(move||a.enroll_physical().unwrap());
        let y=thread::spawn(move||{b.close().unwrap();b.try_retire().unwrap()});
        let t=x.join().unwrap();let early=y.join().unwrap();assert_eq!(early,t.is_none());
        assert!(matches!(r.begin_handler(),Err(Error::Closed)));
        if let Some(t)=t{assert!(r.settle_physical(&t).unwrap())}
        assert!(r.try_retire().unwrap()&&r.enroll_physical().unwrap().is_none());
    });
}
#[test]
fn quarantine_vs_settle_preserves_peer_and_storage(){
    loom::model(||{
        let r=make();let p=r.register(1,8).unwrap();let h=r.begin_handler().unwrap();
        let mut w=r.launch(&p,&h).unwrap();assert!(w.request_cancel().unwrap());w.run(|b|b[0]=7).unwrap();
        w.settle(|b,o|{assert!(o.is_ok());assert_eq!(b[0],7)}).unwrap().unwrap();
        r.finish_handler(&h).unwrap();
        let t=r.enroll_physical().unwrap().unwrap();let peer=r.enroll_physical().unwrap().unwrap();
        r.close().unwrap();
        let a=r.clone();let b=r.clone();let x=t.clone();let y=t.clone();
        let q=thread::spawn(move||a.quarantine_physical(&x).unwrap());
        let d=thread::spawn(move||b.settle_physical(&y).unwrap());
        let q=q.join().unwrap();let d=d.join().unwrap();assert_ne!(q,d);
        assert!(!r.try_retire().unwrap());let s=r.snapshot().unwrap();assert_eq!((s.work,s.io_bytes,s.pools[0].storage_bytes),(0,0,0));
        let s=r.physical_snapshot().unwrap();assert_eq!((s.live,s.quarantine,s.failed),(1,usize::from(q),q));
        assert_eq!(r.settle_physical(&peer).unwrap(),d);assert_eq!(r.try_retire().unwrap(),d);
    });
}
#[test]
fn abandonment_cannot_be_repaid_by_physical_return(){
    loom::model(||{
        let r=make();let p=r.register(1,8).unwrap();let h=r.begin_handler().unwrap();let w=r.launch(&p,&h).unwrap();
        let t=r.enroll_physical().unwrap().unwrap();r.finish_handler(&h).unwrap();r.close().unwrap();
        let a=r.clone();let b=r.clone();let x=t.clone();
        let dropper=thread::spawn(move||{drop(w);assert!(!a.try_retire().unwrap());});
        let physical=thread::spawn(move||{assert!(b.settle_physical(&x).unwrap());assert!(!b.try_retire().unwrap());});
        dropper.join().unwrap();physical.join().unwrap();
        let s=r.snapshot().unwrap();assert_eq!((s.work,s.io_bytes,s.pools[0].quarantined),(1,8,1));
        assert!(!r.try_retire().unwrap());assert_eq!(r.physical_snapshot().unwrap().live,0);
    });
}

// Exercise the same observer contract as the OS-thread regression, through
// the actual registry's Loom mutex. No modeled OS driver or std Arc lifetime.
#[test]
fn held_callback_blocks_observer_after_physical_return(){
    loom::model(||{
        let r=make();let p=r.register(1,8).unwrap();let h=r.begin_handler().unwrap();
        let mut w=r.launch(&p,&h).unwrap();let t=r.enroll_physical().unwrap().unwrap();
        w.run(|b|b[0]=42).unwrap();r.finish_handler(&h).unwrap();r.close().unwrap();
        let (entered,seen)=loom::sync::mpsc::channel();
        let (release,hold)=loom::sync::mpsc::channel();
        let worker=thread::spawn(move||{
            w.settle(|b,o|{entered.send(()).unwrap();hold.recv().unwrap();assert!(o.is_ok()&&b[0]==42)}).unwrap().unwrap();
        });
        seen.recv().unwrap();
        assert!(r.settle_physical(&t).unwrap());
        let before=r.try_retire().unwrap();let s=r.snapshot().unwrap();let ph=r.physical_snapshot().unwrap();
        release.send(()).unwrap();worker.join().unwrap();
        assert!(!before&&!s.retired);
        assert_eq!((s.work,s.io_bytes,s.pools[0].leased,s.pools[0].storage_bytes),(1,8,1,8));
        assert_eq!((ph.live,ph.cancelled,ph.quarantine,ph.failed),(0,0,0,false));
        assert!(r.try_retire().unwrap());let s=r.snapshot().unwrap();
        assert_eq!((s.work,s.io_bytes,s.pools[0].storage_bytes),(0,0,0));
        assert!(!r.settle_physical(&t).unwrap());
    });
}
#[test]
fn last_receipt_or_quarantine_races_actual_observer(){
    for quarantine in [false,true]{
        loom::model(move||{
            let r=make();let t=r.enroll_physical().unwrap().unwrap();
            assert!(r.cancel_physical(&t).unwrap());r.close().unwrap();assert!(!r.try_retire().unwrap());
            let a=r.clone();let x=t.clone();
            let worker=thread::spawn(move||if quarantine{a.quarantine_physical(&x).unwrap()}else{a.settle_physical(&x).unwrap()});
            let early=r.try_retire().unwrap();
            if early{
                let p=r.physical_snapshot().unwrap();
                assert_eq!((p.live,p.cancelled,p.quarantine,p.failed),(0,0,0,false));
                assert!(r.snapshot().unwrap().retired);
            }
            assert!(worker.join().unwrap());if quarantine{assert!(!early);}
            assert_eq!(r.try_retire().unwrap(),!quarantine);
            assert_eq!(r.try_retire().unwrap(),!quarantine);
            assert_eq!(r.snapshot().unwrap().retired,!quarantine);
            assert!(!r.settle_physical(&t).unwrap()&&!r.quarantine_physical(&t).unwrap());
        });
    }
}
