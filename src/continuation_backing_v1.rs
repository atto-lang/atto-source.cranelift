//! Trusted host-owned continuation backing; not compiler or scheduler lowering.
//! Stop seals admission; existing read/execution leases drain. The final lease
//! releases the actual native scope, which frees before refund. No raw slice
//! escapes the mutex. An abandoned live lease intentionally retains the debt.
use crate::multi_pool_reservation_ledger_v1::Ledger;
use crate::multi_pool_scoped_allocation_v1::{AllocationError, ScopedAllocation};
use std::sync::Mutex;

struct State<'a,const P:usize,const S:usize>{
    scope:Option<ScopedAllocation<'a,P,S>>, stopped:bool, readers:usize, writer:bool,
}
pub struct ContinuationBacking<'a,const P:usize,const S:usize>{state:Mutex<State<'a,P,S>>}
pub struct ReadLease<'b,'a,const P:usize,const S:usize>{owner:&'b ContinuationBacking<'a,P,S>}
pub struct ExecutionLease<'b,'a,const P:usize,const S:usize>{owner:&'b ContinuationBacking<'a,P,S>}
impl<'a,const P:usize,const S:usize> ContinuationBacking<'a,P,S>{
    pub fn new(ledger:&'a Ledger<P,S>,request:[Option<u64>;P])->Result<Self,AllocationError>{
        Ok(Self{state:Mutex::new(State{scope:Some(ScopedAllocation::new(ledger,request)?),stopped:false,readers:0,writer:false})})
    }
    fn drain(s:&mut State<'a,P,S>){
        if s.stopped&&s.readers==0&&!s.writer{drop(s.scope.take());}
    }
    pub fn stop(&self)->bool{
        let mut s=self.state.lock().unwrap();
        if s.stopped{return false}
        s.stopped=true;Self::drain(&mut s);true
    }
    pub fn retired(&self)->bool{self.state.lock().unwrap().scope.is_none()}
    pub fn try_read(&self)->Option<ReadLease<'_,'a,P,S>>{
        let mut s=self.state.lock().unwrap();
        if s.stopped||s.writer||s.readers>=4096{return None}
        s.readers+=1;Some(ReadLease{owner:self})
    }
    pub fn try_execute(&self)->Option<ExecutionLease<'_,'a,P,S>>{
        let mut s=self.state.lock().unwrap();
        if s.stopped||s.writer||s.readers!=0{return None}
        s.writer=true;Some(ExecutionLease{owner:self})
    }
    fn read(&self,p:usize,i:usize)->Option<u8>{
        let s=self.state.lock().unwrap();
        s.scope.as_ref()?.data(p)?.get(i).copied()
    }
}
impl<const P:usize,const S:usize> ReadLease<'_,'_,P,S>{
    pub fn read(&self,p:usize,i:usize)->Option<u8>{self.owner.read(p,i)}
}
impl<const P:usize,const S:usize> ExecutionLease<'_,'_,P,S>{
    pub fn read(&self,p:usize,i:usize)->Option<u8>{self.owner.read(p,i)}
    pub fn write(&mut self,p:usize,i:usize,v:u8)->bool{
        let mut s=self.owner.state.lock().unwrap();
        if let Some(cell)=s.scope.as_mut().and_then(|a|a.data_mut(p)).and_then(|a|a.get_mut(i)){*cell=v;true}else{false}
    }
}
impl<const P:usize,const S:usize> Drop for ReadLease<'_,'_,P,S>{
    fn drop(&mut self){let mut s=self.owner.state.lock().unwrap();s.readers-=1;ContinuationBacking::drain(&mut s);}
}
impl<const P:usize,const S:usize> Drop for ExecutionLease<'_,'_,P,S>{
    fn drop(&mut self){let mut s=self.owner.state.lock().unwrap();s.writer=false;ContinuationBacking::drain(&mut s);}
}
