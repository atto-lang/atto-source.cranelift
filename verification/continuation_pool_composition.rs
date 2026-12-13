//! Test-only trusted adapter, not physical allocator or scheduler integration.
#[allow(dead_code)]
#[path = "../src/multi_pool_reservation_ledger_v1.rs"]
mod pool;
#[allow(dead_code)]
#[path = "../src/select_continuation_fence.rs"]
mod fence;
use fence::Fence;
use pool::Ledger;
const COST: [[u64;2];2] = [[u64::MAX-1,2],[1,u64::MAX-2]];
const PLANS: [&[usize];5] = [&[0,1,2,2],&[3,0,2,4,2,2],&[3,0,4,5,2],&[3,4,2,0,2],&[3,0,2,4,5,2]];
struct Model { queued:bool, running:bool, closed:bool, held:bool, failed:bool }
impl Model { fn new()->Self{Self{queued:true,running:false,closed:false,held:true,failed:false}} }
#[derive(Default)]
struct Count { histories:u64, steps:u64, denied:u64, refunds:u64, quarantines:u64 }
fn run(a:&[usize],b:&[usize],order:&[usize],c:&mut Count){
    let pool=Ledger::<2,3>::new([u64::MAX;2]);
    let fences=[Fence::new(1,1).unwrap(),Fence::new(1,1).unwrap()];
    let receipts=COST.map(|v|pool.reserve(v.map(Some)).unwrap());
    let tickets=fences.each_ref().map(|f|f.register(1).unwrap());
    let mut execution=[None,None];
    let mut m=[Model::new(),Model::new()];
    let mut held=[true;2];let mut failed=[false;2];
    let plans=[a,b];let mut pos=[0;2];
    for &i in order{
        let op=plans[i][pos[i]];pos[i]+=1;
        let f=&fences[i];let s=&mut m[i];
        match op{
            0=>{assert_eq!(f.close(),!s.closed);s.closed=true;s.queued=false;}
            1=>assert_eq!(f.retirement_ready(),s.closed&&!s.running),
            2=>{
                let expect=s.closed&&!s.running&&s.held&&!s.failed;
                let actual=f.retirement_ready()&&held[i]&&!failed[i]&&pool.acknowledge_reclaim(&receipts[i]).is_ok();
                assert_eq!(actual,expect,"refund gate");
                if actual{held[i]=false;s.held=false;c.refunds+=1;assert!(pool.acknowledge_reclaim(&receipts[i]).is_err());}
                else{c.denied+=1;}
            }
            3=>{execution[i]=f.claim(&tickets[i]);assert_eq!(execution[i].is_some(),s.queued&&!s.closed);s.queued=false;s.running=true;}
            4=>{let lease=execution[i].take();assert_eq!(lease.is_some(),s.running);drop(lease);s.running=false;assert!(execution[i].is_none());}
            5=>{assert!(f.retirement_ready()&&held[i]);failed[i]=true;s.failed=true;c.quarantines+=1;}
            _=>unreachable!(),
        }
        let mut expected=[0u64;2];
        for j in 0..2{
            assert_eq!(fences[j].counts(),(usize::from(m[j].queued),usize::from(m[j].running)));
            assert_eq!(fences[j].retirement_ready(),m[j].closed&&!m[j].running);
            if m[j].held{for (k,v) in expected.iter_mut().enumerate(){*v=v.checked_add(COST[j][k]).unwrap();}}
        }
        assert_eq!(pool.used(),Ok(expected),"vector conservation");
        for (k,&v) in expected.iter().enumerate(){
            let mut request=[None;2];request[k]=Some(1);
            let probe=pool.reserve(request);
            assert_eq!(probe.is_ok(),v!=u64::MAX,"capacity");
            if let Ok(r)=probe{pool.acknowledge_reclaim(&r).unwrap();assert!(pool.acknowledge_reclaim(&r).is_err());}
            assert_eq!(pool.used(),Ok(expected));
        }
        c.steps+=1;
    }
    assert_eq!(pos,[a.len(),b.len()]);c.histories+=1;
}
fn enumerate(a:&[usize],b:&[usize],i:usize,j:usize,order:&mut Vec<usize>,c:&mut Count){
    if i==a.len()&&j==b.len(){run(a,b,order,c);return;}
    if i<a.len(){order.push(0);enumerate(a,b,i+1,j,order,c);order.pop();}
    if j<b.len(){order.push(1);enumerate(a,b,i,j+1,order,c);order.pop();}
}
fn main(){
    let mut c=Count::default();
    // Independent binomial schedule census and fixed local outcomes.
    let outcomes = [[1u64,1,0],[2,1,0],[1,0,1],[1,1,0],[2,0,1]];
    for (i,a) in PLANS.iter().enumerate() {
        for (j,b) in PLANS.iter().enumerate() {
            let mut n=1u64;
            for k in 1..=a.len() { n=n*(b.len()+k) as u64/k as u64; }
            let (h,s,d,r,q)=(c.histories,c.steps,c.denied,c.refunds,c.quarantines);
            enumerate(a,b,0,0,&mut Vec::new(),&mut c);
            assert_eq!((c.histories-h,c.steps-s),(n,n*(a.len()+b.len()) as u64),"per-plan schedule census");
            assert_eq!(c.denied-d,n*(outcomes[i][0]+outcomes[j][0]),"per-plan denial census");
            assert_eq!(c.refunds-r,n*(outcomes[i][1]+outcomes[j][1]),"per-plan refund census");
            assert_eq!(c.quarantines-q,n*(outcomes[i][2]+outcomes[j][2]),"per-plan quarantine census");
        }
    }
    assert_eq!((c.histories,c.steps,c.denied,c.refunds,c.quarantines),(9814,108584,31556,10556,9072));
    println!("RUST_HOST_POOL_COMPOSITION_PASS histories={} operations={} capacity_probes={} denied={} refunds={} quarantines={}",c.histories,c.steps,c.steps*2,c.denied,c.refunds,c.quarantines);
}
