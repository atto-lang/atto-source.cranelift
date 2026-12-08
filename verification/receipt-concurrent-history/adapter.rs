#[path="../../src/multi_pool_reservation_ledger_v1.rs"]
mod production;
use production::Ledger;
use std::sync::{Barrier,atomic::{AtomicUsize,Ordering}};
use std::thread;
fn main(){
 for r in 0..192{
  let a=Ledger::<2,2>::new([8,8]);let b=Ledger::<2,2>::new([8,8]);
  let old=a.reserve([Some(1),Some(0)]).unwrap();
  let _peer=a.reserve([Some(0),Some(2)]).unwrap();
  let _foreign=b.reserve([Some(3),Some(0)]).unwrap();
  let _foreign_peer=b.reserve([Some(0),Some(4)]).unwrap();
  let clock=AtomicUsize::new(0);let pre=match r%3{1=>Some(0),2=>Some(3),_=>None};
  let gate=Barrier::new(if pre.is_some(){4}else{5});
  let call=|op:usize,concurrent:bool|{
   let start=clock.fetch_add(1,Ordering::SeqCst)+1;
   if concurrent{gate.wait();}
   let (ok,x,y)=match op{
    0|1=>(a.acknowledge_reclaim(&old).is_ok(),0,0),
    2=>(b.acknowledge_reclaim(&old).is_ok(),0,0),
    3=>(a.reserve([Some(2),Some(1)]).is_ok(),0,0),
    _=>{let s=a.used().unwrap();(true,s[0],s[1])}
   };
   let end=clock.fetch_add(1,Ordering::SeqCst)+1;
   (start,end,u8::from(ok),x,y)
  };
  let mut events=[None;5];if let Some(i)=pre{events[i]=Some(call(i,false));}
  thread::scope(|s|{
   let mut threads=Vec::new();let f=&call;
   for i in 0..5{if Some(i)!=pre{threads.push((i,s.spawn(move||f(i,true))));}}
   for (i,t) in threads{events[i]=Some(t.join().unwrap());}
  });
  for (i,e) in events.into_iter().enumerate(){let (start,end,ok,x,y)=e.unwrap();println!("{r} {i} {start} {end} {ok} {x} {y}");}
  let x=a.used().unwrap();let y=b.used().unwrap();println!("F {r} {} {} {} {}",x[0],x[1],y[0],y[1]);
 }
}
