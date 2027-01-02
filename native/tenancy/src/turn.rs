//! Turns that do not hold a thread. Each host has one thread that takes the ends of its turns out of the core's queue.
use crate::ffi::{self, Raw};
use crate::{CallError, Status};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

type Outcome = Result<Vec<u8>, CallError>;

enum State {
    Running(Option<Waker>),
    Ended(Outcome),
    Taken,
}
struct Shared {
    state: Mutex<State>,
    ended: Condvar,
}
impl Shared {
    fn new(state: State) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(state),
            ended: Condvar::new(),
        })
    }
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn end(&self, outcome: Outcome) {
        let before = std::mem::replace(&mut *self.lock(), State::Ended(outcome));
        self.ended.notify_all();
        if let State::Running(Some(waker)) = before {
            waker.wake(); // after the lock is released, because it may poll at once
        }
    }
}

/// An asynchronous turn, as a future for any executor. Dropping it does not stop the turn.
pub struct TenantTurn(Arc<Shared>);

impl TenantTurn {
    pub(crate) fn refused(error: CallError) -> Self {
        Self(Shared::new(State::Ended(Err(error))))
    }

    /// Blocks until the turn ends, for callers without an executor.
    pub fn wait(self) -> Result<Vec<u8>, CallError> {
        let mut state = self.0.lock();
        loop {
            match std::mem::replace(&mut *state, State::Taken) {
                State::Ended(outcome) => return outcome,
                running => *state = running,
            }
            state = self
                .0
                .ended
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    pub fn is_ended(&self) -> bool {
        !matches!(*self.0.lock(), State::Running(_))
    }
}
impl Future for TenantTurn {
    type Output = Result<Vec<u8>, CallError>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let mut state = self.0.lock();
        match std::mem::replace(&mut *state, State::Taken) {
            State::Ended(outcome) => Poll::Ready(outcome),
            State::Running(_) => {
                *state = State::Running(Some(context.waker().clone()));
                Poll::Pending
            }
            State::Taken => panic!("a tenant turn was polled after it had completed"),
        }
    }
}

/// Closing it lets its thread end, which frees the native queue. The owner must have ended every turn before.
pub(crate) struct Queue(Raw);
// SAFETY: the C API allows a queue on any thread.
unsafe impl Send for Queue {}
unsafe impl Sync for Queue {}

impl Queue {
    pub(crate) fn new() -> Option<Self> {
        let raw = unsafe { ffi::ores_vm_c_queue_new() };
        if raw.is_null() {
            return None;
        }
        let drained = Queue(raw);
        let thread = std::thread::Builder::new()
            .name("tenant VM turns".into())
            .spawn(move || {
                let queue = std::mem::ManuallyDrop::new(drained); // this is not the owner, so it must not close it
                drain(queue.0);
            });
        if thread.is_err() {
            return None; // dropping the closure closed the queue, and nothing uses it
        }
        Some(Self(raw))
    }

    /// `start` gets the native queue and a token, and has to report `Status::Ok` only if the core accepted the turn.
    pub(crate) fn start(&self, start: impl FnOnce(Raw, u64) -> Status) -> TenantTurn {
        let shared = Shared::new(State::Running(None));
        let token = Arc::into_raw(shared.clone());
        let status = start(self.0, token as u64);
        if status == Status::Ok {
            return TenantTurn(shared);
        }
        // SAFETY: a refused turn gets no end, so this is the only use of the token.
        drop(unsafe { Arc::from_raw(token) });
        TenantTurn::refused(CallError { status, needed: 0 })
    }
}
impl Drop for Queue {
    fn drop(&mut self) {
        unsafe { ffi::ores_vm_c_queue_close(self.0) }
    }
}

fn drain(queue: Raw) {
    const BATCH: u32 = 64;
    let mut ends: Vec<ffi::TurnEnd> = Vec::with_capacity(BATCH as usize);
    loop {
        let count = unsafe { ffi::ores_vm_c_queue_take(queue, ends.as_mut_ptr(), BATCH) };
        if count == 0 {
            break;
        }
        // SAFETY: the core filled in that many.
        unsafe { ends.set_len(count as usize) };
        for end in ends.drain(..) {
            let status = Status::from_code(end.status);
            let outcome = if status != Status::Ok {
                Err(CallError { status, needed: 0 })
            } else if end.reply.is_null() {
                Ok(Vec::new())
            } else {
                // SAFETY: the reply is valid until the end is freed.
                Ok(
                    unsafe { std::slice::from_raw_parts(end.reply, end.reply_length as usize) }
                        .to_vec(),
                )
            };
            unsafe { ffi::ores_vm_c_turn_end_free(&end) };
            // SAFETY: the core returns each token once.
            unsafe { Arc::from_raw(end.token as *const Shared) }.end(outcome);
        }
    }
    // SAFETY: it is closed and every turn has ended, so nobody uses it any more.
    unsafe { ffi::ores_vm_c_queue_free(queue) };
}
