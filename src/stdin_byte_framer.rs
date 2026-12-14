//! Serialized descriptor-local byte framing. The broker retains unread tails;
//! the existing stdin lease owns physical tickets and validates UTF-8.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status { NeedInput, Record, Eof, Quota, Busy }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step { pub status: Status, pub consumed: usize }
pub struct StdinByteFramer {
    buffer: Box<[u8]>, used: usize, length: usize,
    ready: bool, ended: bool, failed: bool,
}
impl StdinByteFramer {
    pub fn new(limit: usize) -> Option<Self> {
        if !(1..=65536).contains(&limit) { return None; }
        Some(Self { buffer: vec![0; limit+1].into_boxed_slice(), used: 0,
            length: 0, ready: false, ended: false, failed: false })
    }
    fn clear(&mut self) {
        self.buffer[..self.used].fill(0); self.used=0; self.length=0; self.ready=false;
    }
    fn quota(&mut self) -> Status { self.clear(); self.failed=true; Status::Quota }
    pub fn feed(&mut self, input: &[u8]) -> Step {
        let step=|status,consumed| Step{status,consumed};
        if self.failed { return step(Status::Quota,0); }
        if self.ready { return step(Status::Busy,0); }
        if self.ended { return step(Status::Eof,0); }
        let limit=self.buffer.len()-1;
        for (i,&b) in input.iter().enumerate() {
            if b==10 {
                self.length=self.used-usize::from(self.used>0 && self.buffer[self.used-1]==13);
                self.ready=true; return step(Status::Record,i+1);
            }
            if self.used==self.buffer.len() || (self.used==limit && b!=13) {
                return step(self.quota(),i+1);
            }
            self.buffer[self.used]=b; self.used+=1;
        }
        step(Status::NeedInput,input.len())
    }
    pub fn finish(&mut self) -> Status {
        if self.failed { return Status::Quota; }
        if self.ready { return Status::Busy; }
        if self.ended { return Status::Eof; }
        self.ended=true;
        if self.used==0 { return Status::Eof; }
        if self.used==self.buffer.len() { return self.quota(); }
        self.length=self.used; self.ready=true; Status::Record
    }
    pub fn record(&self) -> Option<&[u8]> {
        self.ready.then(|| &self.buffer[..self.length])
    }
    pub fn acknowledge(&mut self) -> bool {
        if !self.ready { return false; }
        self.clear(); true
    }
}
