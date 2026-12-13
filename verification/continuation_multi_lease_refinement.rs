// Standalone executable against the actual Cranelift host fence.
// Same bounded multi-lease suffix corpus as Forge #795, LLVM #1719, .NET #770.
// Option wrappers model absent handles; Rust release is affine Drop, not a retryable method.
#[path = "../src/select_continuation_fence.rs"]
mod fence;
use fence::{AdmissionError, Execution, Fence, Ticket};

#[derive(Clone, Copy, PartialEq, Eq)]
enum S { Unused, Pending, Held, Settled }
struct Model { gen:u64, closed:bool, s:[S;3] }
impl Model {
    fn count(&self, x:S)->usize {self.s.iter().filter(|v| **v==x).count()}
    fn admit(&mut self,i:usize)->Result<(),AdmissionError>{
        if self.closed {return Err(AdmissionError::Closed)}
        if self.count(S::Pending)+self.count(S::Held)>=2{return Err(AdmissionError::Capacity)}
        self.s[i]=S::Pending;Ok(())
    }
    fn change(&mut self,i:usize,from:S,to:S)->bool{
        if self.s[i]!=from{return false} self.s[i]=to;true
    }
    fn clear(&mut self){for x in &mut self.s{if *x==S::Pending{*x=S::Settled}}}
    fn advance(&mut self,wanted:u64)->Result<bool,AdmissionError>{
        if self.closed||wanted!=self.gen||self.count(S::Held)!=0{return Ok(false)}
        self.gen=self.gen.checked_add(1).ok_or(AdmissionError::IdentityExhausted)?;
        self.clear();Ok(true)
    }
    fn close(&mut self)->bool{if self.closed{return false}self.closed=true;self.clear();true}
}
fn check(f:&Fence,m:&Model,e:&[Option<Execution>;3]){
    assert_eq!(f.counts(),(m.count(S::Pending),m.count(S::Held)),"physical counts");
    assert!(m.count(S::Pending)+m.count(S::Held)<=2);
    assert_eq!(f.retirement_ready(),m.closed&&m.count(S::Held)==0&&m.count(S::Pending)==0);
    for (i,lease) in e.iter().enumerate(){
        assert_eq!(lease.is_some(),m.s[i]==S::Held,"lease wrapper identity");
        if let Some(l)=lease{assert_eq!(l.generation(),m.gen,"lease generation")}
    }
}
fn run(initial:u64,profile:usize){
    let(mut steps,mut calls,mut two,mut partial,mut third,mut stale,mut exhaust)=(0,0,0,0,0,0,0);
    for code in 0..50625 {
        let f=Fence::new(initial,2).unwrap();
        let mut m=Model{gen:initial,closed:false,s:[S::Unused;3]};
        let mut t:[Option<Ticket>;3]=[None,None,None];
        let mut e:[Option<Execution>;3]=[None,None,None];
        if profile!=0{
            for i in 0..2{
                m.admit(i).unwrap();t[i]=Some(f.register(initial).unwrap());
                if i==0||profile==2{
                    assert!(m.change(i,S::Pending,S::Held));
                    e[i]=f.claim(t[i].as_ref().unwrap());assert!(e[i].is_some());
                }
            }
        }
        check(&f,&m,&e);
        let mut digits=code;
        for _ in 0..4{
            let op=digits%15;let i=op%3;digits/=15;
            match op{
                0..=2=>{if m.s[i]==S::Unused{
                    calls+=1;let is_third=i==2&&m.s[0]!=S::Unused&&m.s[1]!=S::Unused;
                    let expected=m.admit(i);
                    match f.register(m.gen){
                        Ok(ticket)=>{assert_eq!(expected,Ok(()),"admission");t[i]=Some(ticket);third+=usize::from(is_third);}
                        Err(err)=>assert_eq!(expected,Err(err),"admission denial"),
                    }
                }}
                3..=5=>{
                    calls+=1;let old=m.s[i]!=S::Unused;let expected=m.change(i,S::Pending,S::Held);
                    let actual=t[i].as_ref().and_then(|ticket|f.claim(ticket));
                    assert_eq!(actual.is_some(),expected,"claim");
                    if expected{e[i]=actual}else{stale+=usize::from(old)}
                }
                6..=8=>{
                    calls+=1;assert_eq!(t[i].as_ref().is_some_and(Ticket::close),m.change(i,S::Pending,S::Settled),"cancel");
                }
                9..=11=>{
                    calls+=1;let both=m.count(S::Held)==2;let expected=m.change(i,S::Held,S::Settled);
                    let actual=e[i].take();assert_eq!(actual.is_some(),expected,"release");drop(actual);
                    partial+=usize::from(both&&expected);
                }
                12..=13=>{
                    calls+=1;let wanted=if op==12{m.gen}else{m.gen-1};
                    let expected=m.advance(wanted);assert_eq!(f.advance(wanted),expected,"advance");
                    exhaust+=usize::from(expected==Err(AdmissionError::IdentityExhausted));
                }
                14=>{calls+=1;assert_eq!(f.close(),m.close(),"close");}
                _=>unreachable!()
            }
            steps+=1;two+=usize::from(m.count(S::Held)==2);check(&f,&m,&e);
        }
        f.close();drop(e);assert!(f.retirement_ready(),"conditional retirement");
    }
    println!("MULTI_LEASE_PASS initial={} profile={profile} words=50625 steps={steps} calls={calls} two_held={two} partial_release={partial} third_admission={third} stale_claims={stale} exhausted={exhaust}",if initial==1{"one"}else{"near_max"});
}
fn main(){for initial in [1,u64::MAX-1]{for profile in 0..3{run(initial,profile)}}}
