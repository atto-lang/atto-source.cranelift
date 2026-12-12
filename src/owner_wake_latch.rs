//! Host-only, single-owner coalescing wake hint. Not an execution lease.
//! Publish queue metadata before signaling; seal and quiesce producers before
//! close. Only idle host code may wait. Mutex/condvar may block; not hard RT.
use std::sync::{Condvar, Mutex};
use std::thread::{self, ThreadId};
use std::time::Duration;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Wake { Ready, Closed, Timeout, Foreign, Poisoned }
#[derive(Default)]
struct State { pending: bool, closed: bool }

pub struct OwnerWakeLatch {
    owner: ThreadId,
    state: Mutex<State>,
    cv: Condvar,
}
impl OwnerWakeLatch {
    pub fn new() -> Self {
        Self { owner: thread::current().id(), state: Mutex::new(State::default()), cv: Condvar::new() }
    }
    pub fn signal(&self) -> Result<bool, Wake> {
        let mut s = self.state.lock().map_err(|_| Wake::Poisoned)?;
        if s.closed { return Ok(false); }
        s.pending = true;
        drop(s);
        self.cv.notify_one();
        Ok(true)
    }
    pub fn close(&self) -> Result<(), Wake> {
        let mut s = self.state.lock().map_err(|_| Wake::Poisoned)?;
        s.closed = true;
        drop(s);
        self.cv.notify_all();
        Ok(())
    }
    pub fn wait_for(&self, timeout: Duration) -> Wake {
        if thread::current().id() != self.owner { return Wake::Foreign; }
        let Ok(s) = self.state.lock() else { return Wake::Poisoned; };
        let Ok((mut s, _)) = self.cv.wait_timeout_while(s, timeout, |s| !s.pending && !s.closed)
            else { return Wake::Poisoned; };
        if s.pending { s.pending = false; Wake::Ready }
        else if s.closed { Wake::Closed }
        else { Wake::Timeout }
    }
}
impl Default for OwnerWakeLatch {
    fn default() -> Self { Self::new() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};
    #[test]
    fn coalescing_close_and_foreign() {
        let latch = Arc::new(OwnerWakeLatch::new());
        assert_eq!(latch.wait_for(Duration::ZERO), Wake::Timeout);
        assert_eq!(latch.signal(), Ok(true));
        assert_eq!(latch.signal(), Ok(true));
        assert_eq!(latch.wait_for(Duration::ZERO), Wake::Ready);
        assert_eq!(latch.wait_for(Duration::ZERO), Wake::Timeout);
        let foreign = latch.clone();
        assert_eq!(thread::spawn(move || foreign.wait_for(Duration::ZERO)).join().unwrap(), Wake::Foreign);
        assert_eq!(latch.signal(), Ok(true));
        assert_eq!(latch.close(), Ok(()));
        assert_eq!(latch.signal(), Ok(false));
        assert_eq!(latch.wait_for(Duration::ZERO), Wake::Ready);
        assert_eq!(latch.wait_for(Duration::ZERO), Wake::Closed);
    }
    #[test]
    fn publish_wait_race() {
        const N: usize = 20_000;
        let latch = Arc::new(OwnerWakeLatch::new());
        let published = Arc::new(AtomicUsize::new(0));
        let signaled = Arc::new(AtomicUsize::new(0));
        let observed = Arc::new(AtomicUsize::new(0));
        let (l,p,s,o)=(latch.clone(),published.clone(),signaled.clone(),observed.clone());
        let producer = thread::spawn(move || {
            for i in 1..=N {
                while o.load(Ordering::Acquire) != i-1 { thread::yield_now(); }
                p.store(i,Ordering::Release);
                assert_eq!(l.signal(),Ok(true));
                s.store(i,Ordering::Release);
            }
        });
        for i in 1..=N {
            if i%2==0 { while signaled.load(Ordering::Acquire)!=i { thread::yield_now(); } }
            assert_eq!(latch.wait_for(Duration::from_secs(2)),Wake::Ready);
            assert_eq!(published.load(Ordering::Acquire),i);
            observed.store(i,Ordering::Release);
        }
        producer.join().unwrap();
    }
    #[test]
    fn owner_identity_not_recycled_and_close_wakes() {
        let orphan=thread::spawn(OwnerWakeLatch::new).join().unwrap();
        let orphan=Arc::new(orphan);
        for _ in 0..64 {
            let o=orphan.clone();
            thread::spawn(move || {
                let local=OwnerWakeLatch::new();
                assert_eq!(local.signal(),Ok(true));
                assert_eq!(local.wait_for(Duration::ZERO),Wake::Ready);
                assert_eq!(o.wait_for(Duration::ZERO),Wake::Foreign);
            }).join().unwrap();
        }
        let latch=Arc::new(OwnerWakeLatch::new());
        let closer=latch.clone();
        let t=thread::spawn(move || closer.close().unwrap());
        assert_eq!(latch.wait_for(Duration::from_secs(2)),Wake::Closed);
        t.join().unwrap();
    }
}
