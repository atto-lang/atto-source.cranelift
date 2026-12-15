//! Actual receipt state machine and mutex operations; immutable owner tokens
//! use std Arc, not modeled refcounting. No scheduler/physical driver proof.
#[path = "../../../src/physical_receipt_registry_v1.rs"]
mod receipt;
use receipt::PhysicalReceiptRegistry as R;
use loom::{sync::Arc,thread};

#[test]
fn admission_vs_seal_and_retire(){
    loom::model(||{
        let r=Arc::new(R::new(1).unwrap());
        let a=r.clone();let b=r.clone();
        let x=thread::spawn(move||a.enroll().unwrap());
        let y=thread::spawn(move||{b.seal().unwrap();b.try_retire().unwrap()});
        let t=x.join().unwrap();let early=y.join().unwrap();
        assert_eq!(early,t.is_none());
        if let Some(t)=t{assert!(r.settle(&t).unwrap());}
        assert!(r.try_retire().unwrap());
        assert!(r.enroll().unwrap().is_none());
        let s=r.snapshot().unwrap();assert!(s.sealed&&s.retired&&!s.failed);
    });
}
#[test]
fn cancel_vs_settle_with_live_peer(){
    loom::model(||{
        let r=Arc::new(R::new(2).unwrap());
        let t=r.enroll().unwrap().unwrap();let peer=r.enroll().unwrap().unwrap();
        r.seal().unwrap();
        let a=r.clone();let x=t.clone();let b=r.clone();let y=t.clone();
        let c=thread::spawn(move||a.request_cancel(&x).unwrap());
        let d=thread::spawn(move||b.settle(&y).unwrap());
        c.join().unwrap();assert!(d.join().unwrap());
        let s=r.snapshot().unwrap();
        assert_eq!((s.live,s.cancelled,s.available),(1,0,1));
        assert!(!r.try_retire().unwrap()&&!r.settle(&t).unwrap());
        assert!(r.settle(&peer).unwrap()&&r.try_retire().unwrap());
    });
}
#[test]
fn quarantine_vs_settle_never_refunds_failure(){
    loom::model(||{
        let r=Arc::new(R::new(2).unwrap());
        let t=r.enroll().unwrap().unwrap();let peer=r.enroll().unwrap().unwrap();
        r.seal().unwrap();
        let a=r.clone();let x=t.clone();let b=r.clone();let y=t.clone();
        let q=thread::spawn(move||a.quarantine(&x).unwrap());
        let d=thread::spawn(move||b.settle(&y).unwrap());
        let q=q.join().unwrap();let d=d.join().unwrap();assert_ne!(q,d);
        let s=r.snapshot().unwrap();assert_eq!(s.failed,q);
        assert_eq!(s.quarantine,usize::from(q));assert_eq!(s.live,1);
        assert!(!r.try_retire().unwrap());assert_eq!(r.settle(&peer).unwrap(),d);
        assert_eq!(r.try_retire().unwrap(),d);
    });
}
#[test]
fn duplicate_settle_and_generation_reuse(){
    loom::model(||{
        let r=Arc::new(R::new(1).unwrap());let t=r.enroll().unwrap().unwrap();
        let a=r.clone();let x=t.clone();let b=r.clone();let y=t.clone();
        let d=thread::spawn(move||a.settle(&x).unwrap());
        let e=thread::spawn(move||b.settle(&y).unwrap());
        assert_ne!(d.join().unwrap(),e.join().unwrap());
        let next=r.enroll().unwrap().unwrap();
        let other=R::new(1).unwrap();let foreign=other.enroll().unwrap().unwrap();
        assert!(!r.settle(&t).unwrap()&&!r.settle(&foreign).unwrap());
        r.seal().unwrap();assert!(!r.try_retire().unwrap());
        assert!(r.settle(&next).unwrap()&&r.try_retire().unwrap());
        assert!(other.settle(&foreign).unwrap());
    });
}
