// Execute the reusable implementation, not a duplicate of its algorithm.
#[path = "../src/left_right_metadata.rs"]
mod metadata;
use metadata::{Store as GenericStore, N, Publish, Step, lookup, valid};
use std::thread;
type Store = GenericStore<2>;
fn main() {
    use Publish::*;
    assert!(GenericStore::<0>::new(0,[(0,0);N]).is_none());
    assert!(Store::new(0,[(0,1),(0,0),(0,0),(0,0)]).is_none());
    let many=GenericStore::<3>::new(0,[(1,7),(0,0),(0,0),(0,0)]).unwrap();
    assert!(many.read(3).is_none());
    let saved=many.read(2).unwrap();
    assert_eq!(saved.lookup(1),Some(7));
    assert_eq!(many.publish(&saved,[(1,8),(0,0),(0,0),(0,0)]),Published);
    assert_eq!(many.step(),Step::Repaired);
    assert_eq!(saved.lookup(1),Some(7));
    assert_eq!(many.read(2).unwrap().lookup(1),Some(8));
    let empty=[(0,0);N];
    let initial=[(1,0),(2,!0),(3,0),(4,!0)];
    let a=Store::new(0,empty).unwrap(); let b=Store::new(0,empty).unwrap();
    let t=a.read(0).unwrap();
    assert_eq!(b.publish(&t,initial),Foreign);
    for bad in [[(1,2),(1,3),(0,0),(0,0)],[(2,1),(1,1),(0,0),(0,0)],[(0,2),(0,0),(0,0),(0,0)],[(0,0),(1,1),(0,0),(0,0)]] {
        assert_eq!(a.publish(&t,bad),Invalid);
        assert_eq!(a.read(0).unwrap().table(),empty);
    }
    assert_eq!(a.publish(&t,initial),Published);
    let f=a.read(0).unwrap();
    assert_eq!(a.publish(&f,empty),RepairPending);
    assert_eq!(a.step(),Step::Repaired);
    assert_eq!(a.publish(&f,empty),Published);
    assert_eq!(a.step(),Step::Repaired);
    assert_eq!(a.publish(&t,initial),Stale);
    assert_eq!(lookup(&a.read(0).unwrap().table(),1),None);
    assert_eq!(lookup(&empty,0),None);
    let e=Store::new(u64::MAX,empty).unwrap();
    assert_eq!(e.publish(&e.read(0).unwrap(),initial),Exhausted);
    let c=Store::new(0,initial).unwrap();
    thread::scope(|scope| {
        for id in 0..2 {
            let c=&c;
            scope.spawn(move || {
                for _ in 0..5000 {
                    loop {
                        let v=c.read(id).unwrap(); assert!(valid(&v.table()));
                        assert_eq!(v.table()[1].1,!v.table()[0].1);
                        assert_eq!(v.table()[3].1,!v.table()[2].1);
                        let mut next=v.table();
                        next[id*2].1+=1; next[id*2+1].1=!next[id*2].1;
                        let p=c.publish(&v,next);
                        if p==Published { break; }
                        assert!(matches!(p,Stale|RepairPending|Busy)); c.step(); thread::yield_now();
                    }
                    c.step();
                }
            });
        }
    });
    c.step(); let end=c.read(0).unwrap();
    assert_eq!(end.revision(),10000); assert_eq!(lookup(&end.table(),1),Some(5000)); assert_eq!(lookup(&end.table(),3),Some(5000));
    assert_eq!(end.table(),[(1,5000),(2,!5000),(3,5000),(4,!5000)]);
    println!("PASS: Rust metadata batch atomicity, malformed tables, rollback and 10000 updates");
}
