//! HOST_ONLY: sealed independent owner-pump composition; no physical I/O claim.
#[path = "../src/owner_completion_pump.rs"]
mod owner_completion_pump;
use owner_completion_pump::{OwnerCompletionPump as Pump, Outcome};
use std::time::Duration;

fn rank(p: &Pump) -> usize {
    let s=p.resource_snapshot().unwrap();
    assert!(s.sealed && s.running<=1);
    assert_eq!(s.capacity,s.free+s.reserved+s.ready+s.running+s.retired);
    let r=3*s.reserved+2*s.ready+s.running;
    assert_eq!(s.drained,r==0);
    r
}
#[test]
fn composed_sealed_drain_rank(){
    let (mut histories,mut steps,mut claims)=(0,0,0);
    for roles in 0..2 { for cancels in 0..16 { for mask in 0u32..256 {
        if mask.count_ones()!=4 {continue;}
        let p=[Pump::new(2).unwrap(),Pump::new(2).unwrap()];
        let t=p.each_ref().map(|x|[x.reserve().unwrap().unwrap(),x.reserve().unwrap().unwrap()]);
        for x in &p {x.seal().unwrap();assert_eq!(rank(x),6);}
        let (mut pos,mut delivered)=([0usize;2],[0usize;2]);
        for k in 0..8 {
            let i=(((mask>>k)&1) as usize)^roles;let j=1-i;
            let op=pos[i];pos[i]+=1;
            let before=rank(&p[i]);let peer=rank(&p[j]);
            assert!(p[i].reserve().unwrap().is_none());
            assert!(!p[i].complete(&t[j][0],999).unwrap());
            assert!(!p[i].cancel(&t[j][0]).unwrap());
            assert_eq!((rank(&p[i]),rank(&p[j])),(before,peer));
            if op<2 {
                if (cancels>>(2*i+op))&1!=0 {
                    assert!(p[i].cancel(&t[i][op]).unwrap());
                    assert_eq!(rank(&p[i])+3,before);
                }else{
                    assert!(p[i].complete(&t[i][op],(10*i+op) as u64).unwrap());
                    assert_eq!(rank(&p[i])+1,before);
                }
            }else{
                let mut expected=delivered[i];
                while expected<2 && (cancels>>(2*i+expected))&1!=0 {expected+=1;}
                let outcome=p[i].run_one(Duration::ZERO,|v|{
                    assert!(expected<2);assert_eq!(v,(10*i+expected) as u64);
                    assert_eq!(rank(&p[i])+1,before);assert_eq!(rank(&p[j]),peer);
                    assert!(!p[i].sealed_and_drained().unwrap());
                    claims+=1;delivered[i]=expected+1;
                }).unwrap();
                if expected==2 {assert_eq!(outcome,Outcome::Drained);assert_eq!(before,0);assert_eq!(rank(&p[i]),before);}
                else {assert_eq!(outcome,Outcome::Ran);assert_eq!(rank(&p[i])+2,before);}
            }
            assert_eq!(rank(&p[j]),peer);steps+=1;
        }
        for i in 0..2 {
            assert_eq!(rank(&p[i]),0);assert!(p[i].sealed_and_drained().unwrap());
            for ticket in &t[i]{assert!(!p[i].cancel(ticket).unwrap());assert!(!p[i].complete(ticket,999).unwrap());}
        }
        histories+=1;
    }}}
    assert_eq!((histories,steps,claims),(2240,17920,4480));
    println!("OWNER_COMPOSED_DRAIN_PASS histories={histories} steps={steps} claims={claims} guest=no");
}
