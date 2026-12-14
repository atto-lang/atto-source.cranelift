//! Serialized descriptor-local broker. The transport owns OS dispatch and must
//! return each chunk ticket once. Keep the broker until revoke + quiescent.
//! Empty chunks are errors; None is EOF. No guest authority or scheduler here.
use crate::stdin_byte_framer::{StdinByteFramer,Status as F};
use crate::stdin_lease_host::{StdinLeaseHost,Kind,Lease,Physical,Read,Error};
use std::sync::atomic::{AtomicU64,Ordering};

static NEXT_CHUNK: AtomicU64=AtomicU64::new(1);
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub struct Chunk(u64);
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum Drive { Idle, ReadChunk(Chunk), Published }
pub struct StdinDescriptorBroker {
    host: StdinLeaseHost, frame: Option<StdinByteFramer>,
    tail: Box<[u8]>, pos: usize, end: usize,
    physical: Option<Physical>, chunk: Option<Chunk>,
    eof: bool, revoked: bool,
}
impl StdinDescriptorBroker {
    pub fn new(record_limit:usize,chunk_limit:usize)->Result<Self,Error>{
        if !(1..=65536).contains(&chunk_limit){return Err(Error::Quota)}
        Ok(Self{host:StdinLeaseHost::new(record_limit)?,
            frame:Some(StdinByteFramer::new(record_limit).map_err(|_|Error::Quota)?),
            tail:vec![0;chunk_limit].into_boxed_slice(),pos:0,end:0,
            physical:None,chunk:None,eof:false,revoked:false})
    }
    pub fn claim(&mut self,kind:Kind)->Result<Lease,Error>{self.host.claim(kind)}
    pub fn request(&mut self,lease:Lease)->Result<Read,Error>{self.host.request(lease)}
    pub fn poll(&mut self,lease:Lease)->Result<Read,Error>{self.host.poll(lease)}
    pub fn cancel(&mut self,lease:Lease)->bool{self.host.cancel(lease)}
    pub fn retained_bytes(&self)->usize{self.end-self.pos}
    pub fn quiescent(&self)->bool{self.host.quiescent()&&self.chunk.is_none()}
    fn clear_tail(&mut self){self.tail[..self.end].fill(0);self.pos=0;self.end=0;}
    fn publish(&mut self,status:F)->Result<Drive,Error>{
        let ticket=self.physical.ok_or(Error::StalePhysical)?;
        match status {
            F::Record=>{
                let frame=self.frame.as_mut().ok_or(Error::SourceFailure)?;
                let record=frame.record().ok_or(Error::SourceFailure)?;
                self.host.complete(ticket,Ok(Some(record)))?;
                frame.acknowledge();
                // Terminal UTF-8 failure must not retain unread bytes.
                if !self.host.accounting().staged { self.clear_tail(); self.frame=None; }
            }
            F::Eof=>self.host.complete(ticket,Ok(None))?,
            _=>{self.host.complete(ticket,Err(()))?;self.clear_tail();self.frame=None;}
        }
        self.physical=None;Ok(Drive::Published)
    }
    pub fn drive(&mut self)->Result<Drive,Error>{
        if self.revoked||self.chunk.is_some()||!self.host.accounting().pending{return Ok(Drive::Idle)}
        if self.physical.is_none(){
            self.physical=self.host.start()?;
            if self.physical.is_none(){return Ok(Drive::Idle)}
        }
        if self.pos<self.end{
            let step=self.frame.as_mut().ok_or(Error::SourceFailure)?.feed(&self.tail[self.pos..self.end]);
            self.tail[self.pos..self.pos+step.consumed].fill(0);self.pos+=step.consumed;
            if self.pos==self.end{self.clear_tail()}
            if step.status!=F::NeedInput{return self.publish(step.status)}
        }
        if self.eof{
            let status=self.frame.as_mut().ok_or(Error::SourceFailure)?.finish();
            return self.publish(status)
        }
        let id=match NEXT_CHUNK.fetch_update(Ordering::Relaxed,Ordering::Relaxed,|n|n.checked_add(1)){
            Ok(id)=>id,Err(_)=>return self.publish(F::Quota)
        };
        let ticket=Chunk(id);self.chunk=Some(ticket);Ok(Drive::ReadChunk(ticket))
    }
    pub fn complete_chunk(&mut self,ticket:Chunk,result:Result<Option<&[u8]>,()>)->Result<(),Error>{
        if self.chunk!=Some(ticket){return Err(Error::StalePhysical)}
        self.chunk=None;
        if self.revoked{
            self.host.complete(self.physical.ok_or(Error::StalePhysical)?,Err(()))?;
            self.physical=None;return Ok(())
        }
        match result{
            Err(())=>{self.publish(F::Quota)?;}
            Ok(None)=>self.eof=true,
            Ok(Some(bytes)) if bytes.is_empty()||bytes.len()>self.tail.len()=>{self.publish(F::Quota)?;}
            Ok(Some(bytes))=>{self.tail[..bytes.len()].copy_from_slice(bytes);self.pos=0;self.end=bytes.len();}
        }
        Ok(())
    }
    pub fn revoke(&mut self)->Result<(),Error>{
        self.revoked=true;self.host.revoke();self.clear_tail();self.frame=None;
        if self.chunk.is_none(){
            if let Some(ticket)=self.physical{self.host.complete(ticket,Err(()))?;self.physical=None;}
        }
        Ok(())
    }
}
