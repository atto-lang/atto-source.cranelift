#[path="../../src/multi_pool_reservation_ledger_v1.rs"]
mod production;
use production::Ledger;
use std::io::{self,BufRead};
fn main(){
 let charges=[[1,0],[0,2],[3,0],[0,4],[2,1],[1,2],[4,1],[1,4]];
 for line in io::stdin().lock().lines(){
  let line=line.unwrap();let values:Vec<usize>=line.split_whitespace().map(|x|x.parse().unwrap()).collect();
  assert_eq!(values.len()%3,0);
  let ledgers=[Ledger::<2,2>::new([8,8]),Ledger::<2,2>::new([8,8])];
  let mut handles:[Option<production::Receipt<'_,2,2>>;8]=std::array::from_fn(|_|None);
  for op in values.chunks_exact(3){
   let (kind,l,h)=(op[0],op[1],op[2]);assert!(kind<=1&&l<=1&&h<=7);
   let ok=if kind==0 { handles[h]=ledgers[l].reserve([Some(charges[h][0]),Some(charges[h][1])]).ok();handles[h].is_some() }
      else { handles[h].as_ref().is_some_and(|r|ledgers[l].acknowledge_reclaim(r).is_ok()) };
   let x=ledgers[0].used().unwrap();let y=ledgers[1].used().unwrap();
   println!("{} {} {} {} {}",u8::from(ok),x[0],x[1],y[0],y[1]);
  }
 }
}
