#[path="../src/multi_pool_reservation_ledger_v1.rs"]
mod actual;
use actual::{Ledger,LedgerError};
fn run<const S:usize>(counts:&mut [usize;4]){
 let orders=[[0,1,2],[0,2,1],[1,0,2],[1,2,0],[2,0,1],[2,1,0]];
 for order in orders{for mask in 0u64..64{
  let l=Ledger::<3,S>::new([2;3]);let foreign=Ledger::<3,S>::new([2;3]);
  let mut handles=[None,None,None];let mut expected=[0;3];let mut occupied=0;
  for i in order{
   let amount=(mask>>(2*i))&3;let mut req=[None;3];req[i]=Some(amount);
   let fit=amount<=2&&occupied<S;
   match l.reserve(req){
    Ok(r)=>{assert!(fit);occupied+=1;expected[i]=amount;assert_eq!(foreign.acknowledge_reclaim(&r),Err(LedgerError::InvalidReceipt));counts[3]+=1;handles[i]=Some(r);},
    Err(e)=>{assert!(!fit);assert_eq!(e,LedgerError::Exhausted);counts[1]+=1;}
   }
   assert_eq!(l.used(),Ok(expected));assert_eq!(foreign.used(),Ok([0;3]));
  }
  for i in order.into_iter().rev(){if let Some(r)=&handles[i]{l.acknowledge_reclaim(r).unwrap();expected[i]=0;assert_eq!(l.used(),Ok(expected));}}
  let next=l.reserve([Some(2);3]).unwrap();
  for h in handles.iter().flatten(){assert_eq!(l.acknowledge_reclaim(h),Err(LedgerError::InvalidReceipt));counts[2]+=1;assert_eq!(l.used(),Ok([2;3]));}
  l.acknowledge_reclaim(&next).unwrap();assert_eq!(l.used(),Ok([0;3]));counts[0]+=1;
 }}
}
fn main(){let mut c=[0;4];run::<1>(&mut c);run::<2>(&mut c);run::<3>(&mut c);assert_eq!(c[0],1152);assert!(c[1]>0&&c[2]>0&&c[2]==c[3]);println!("POOL_SLOT_PERMUTATION_PASS cases={} denied={} stale={} foreign={}",c[0],c[1],c[2],c[3]);}
