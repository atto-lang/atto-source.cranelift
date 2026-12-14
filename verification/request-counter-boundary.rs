// Standalone reference, not compiler/runtime implementation.
fn increment(x:u64, cap:u64)->Option<u64>{if x>=cap {None} else {x.checked_add(1)}}
fn release(i:u64,r:u64)->Option<(u64,u64)>{if r>=i {None} else {let n=r.checked_add(1)?;Some((n,i.checked_sub(n)?))}}
fn main(){
 let b=[0,1,2,(1u64<<32)-1,1<<32,(1<<53)-1,1<<53,(1<<53)+1,(1<<63)-1,1<<63,u64::MAX-2,u64::MAX-1,u64::MAX];
 let mut count=0;
 for x in b {for cap in b {
  let n=increment(x,cap);let r=release(cap,x);
  if x<cap {assert_eq!(n,Some(x+1));assert_eq!(r,Some((x+1,cap-x-1)));assert!(n.unwrap()>x&&n.unwrap()<=cap);}
  else {assert_eq!(n,None);assert_eq!(r,None);}
  count+=1;
 }}
 assert_eq!(u64::MAX.wrapping_add(1),0);
 assert_eq!(increment(u64::MAX,u64::MAX),None);
 assert_eq!(release(u64::MAX,u64::MAX-1),Some((u64::MAX,0)));
 println!("COUNTER_NATIVE_PASS issues={count} releases={count} controls=3 HOST_REFERENCE_ONLY");
}
