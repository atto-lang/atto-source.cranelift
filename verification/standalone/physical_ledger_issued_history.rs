#[path = "../../src/physical_reservation_ledger_v1.rs"]
mod ledger;
use ledger::{LedgerError,Reservation,ReservationLedger};
fn run<const N:usize>() {
    let mut census=[0u64;7];
    for word in 0..32768u32 {
        let owners=[ReservationLedger::<N>::new(3),ReservationLedger::<N>::new(4)];
        let mut issued:Vec<(usize,u64,Option<Reservation<'_,N>>)>=Vec::new();
        let mut code=word;
        for _ in 0..5 {
            let op=code%8; code/=8;
            if op<4 {
                let i=(op/2) as usize; let size=1+(op%2) as u64;
                let (count,used)=issued.iter().filter(|r|r.0==i&&r.2.is_some()).fold((0,0),|(n,b),r|(n+1,b+r.1));
                let ok=count<N&&used+size<=3+i as u64;
                match owners[i].reserve(size) {
                    Ok(r)=>{assert!(ok);issued.push((i,size,Some(r)));census[2]+=1;},
                    Err(e)=>{assert!(!ok);assert_eq!(e,LedgerError::Exhausted);census[3]+=1;}
                }
            } else if !issued.is_empty() {
                let i=((op-4)/2) as usize; let index=if op%2==0 {0}else{issued.len()-1};
                let (owner,_,receipt)=&mut issued[index];
                if let Some(r)=receipt.take() {
                    match owners[i].acknowledge_reclaim(r) {
                        Ok(())=>{assert_eq!(*owner,i);census[4]+=1;},
                        Err((e,r))=>{assert_ne!(*owner,i);assert_eq!(e,LedgerError::InvalidReceipt);*receipt=Some(r);census[5]+=1;}
                    }
                } else {census[6]+=1;} // affine API: consumed receipt cannot be replayed.
            }
            for (i,ledger) in owners.iter().enumerate() {
                let used=issued.iter().filter(|r|r.0==i&&r.2.is_some()).map(|r|r.1).sum();
                assert_eq!(ledger.used(),Ok(used));
            }
            census[1]+=1;
        }
        for (i,_,r) in issued {if let Some(r)=r {owners[i].acknowledge_reclaim(r).unwrap();}}
        for l in &owners {assert_eq!(l.used(),Ok(0));}
        census[0]+=1;
    }
    assert_eq!(census[0],32768);assert_eq!(census[1],163840);
    assert!(census[2..].iter().all(|x|*x>0));
    println!("AFFINE_ISSUED_HISTORY_PASS capacity={N} census={census:?}");
}
#[test] fn actual_issued_histories(){run::<1>();run::<2>();}
#[test] fn unsigned_boundary_and_foreign_return(){
    let a=ReservationLedger::<1>::new(u64::MAX);
    let b=ReservationLedger::<1>::new(u64::MAX);
    assert_eq!(a.reserve(0).unwrap_err(),LedgerError::InvalidSize);
    let r=a.reserve(u64::MAX).unwrap();
    assert_eq!(a.reserve(1).unwrap_err(),LedgerError::Exhausted);
    let (e,r)=b.acknowledge_reclaim(r).unwrap_err();
    assert_eq!(e,LedgerError::InvalidReceipt);assert_eq!(a.used(),Ok(u64::MAX));assert_eq!(b.used(),Ok(0));
    a.acknowledge_reclaim(r).unwrap();assert_eq!(a.used(),Ok(0));
}
