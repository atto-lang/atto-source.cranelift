use std::cell::RefCell;

pub(super) const BEGIN: &str = "ores_native_telemetry_span_begin";
pub(super) const END: &str = "ores_native_telemetry_span_end";
const MAX_DEPTH: usize = 64;
const MAX_RECEIPTS: usize = 1024;

pub struct Span {
    pub id: u64,
    pub parent: u64,
    pub operation: String,
}

/// A native u64 producer distinguishes exact maximum from a lower bound.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LossReport {
    Exact(u64),
    AtLeast(u64),
}

struct Session {
    active: Vec<Span>,
    completed: Vec<Span>,
    lost: u64,
    saturated: bool,
}

impl Session {
    fn new() -> Self {
        Self {
            active: Vec::new(),
            completed: Vec::new(),
            lost: 0,
            saturated: false,
        }
    }
    fn lose(&mut self) {
        if self.lost == u64::MAX {
            self.saturated = true;
        } else {
            self.lost += 1;
        }
    }
    fn finish(mut self) -> (Vec<Span>, LossReport) {
        // A span without a matching close is not a successful receipt.
        for _ in 0..self.active.len() {
            self.lose();
        }
        let loss = if self.saturated {
            LossReport::AtLeast(self.lost)
        } else {
            LossReport::Exact(self.lost)
        };
        (self.completed, loss)
    }
}

struct Recorder {
    last_id: u64,
    session: Option<Session>,
}
thread_local! {
    static RECORDER: RefCell<Recorder> = const { RefCell::new(Recorder { last_id: 0, session: None }) };
}

/// A nested host invocation has its own receipt/loss boundary. The caller's
/// session is restored on both success and Rust host unwind. Token identities
/// are never reset, so a stale inner token cannot close an outer span.
struct SessionGuard {
    previous: Option<Session>,
    restored: bool,
}
impl SessionGuard {
    fn enter() -> Self {
        let previous = RECORDER.with_borrow_mut(|r| r.session.replace(Session::new()));
        Self {
            previous,
            restored: false,
        }
    }
    fn restore(&mut self) -> Option<Session> {
        self.restored = true;
        RECORDER.with_borrow_mut(|r| std::mem::replace(&mut r.session, self.previous.take()))
    }
}
impl Drop for SessionGuard {
    fn drop(&mut self) {
        if !self.restored {
            // Preserve the original panic; no fabricated close receipts.
            drop(self.restore());
        }
    }
}

pub(super) fn record_with_loss<T>(run: impl FnOnce() -> T) -> (T, Vec<Span>, LossReport) {
    let mut guard = SessionGuard::enter();
    let outcome = run();
    let (completed, loss) = guard.restore().expect("active telemetry session").finish();
    (outcome, completed, loss)
}

/// The trusted JIT compiler supplies a readable immutable literal range.
pub(super) unsafe extern "C" fn begin(operation: *const u8, length: u64) -> u64 {
    RECORDER.with_borrow_mut(|recorder| {
        let Recorder { last_id, session } = &mut *recorder;
        let Some(s) = session else {
            return 0;
        };
        if s.active.len() >= MAX_DEPTH || operation.is_null() || !(1..=256).contains(&length) {
            s.lose();
            return 0;
        }
        let Some(id) = last_id.checked_add(1) else {
            s.lose();
            return 0;
        };
        // SAFETY: only trusted generated callers supply a readable static literal.
        let bytes = unsafe { std::slice::from_raw_parts(operation, length as usize) };
        let Ok(operation) = std::str::from_utf8(bytes) else {
            s.lose();
            return 0;
        };
        if operation.chars().any(char::is_control) {
            s.lose();
            return 0;
        }
        let parent = s.active.last().map_or(0, |span| span.id);
        *last_id = id;
        s.active.push(Span {
            id,
            parent,
            operation: operation.to_owned(),
        });
        id
    })
}

pub(super) extern "C" fn end(token: u64) {
    if token == 0 {
        return;
    }
    RECORDER.with_borrow_mut(|recorder| {
        let Some(s) = &mut recorder.session else {
            return;
        };
        if s.active.last().is_none_or(|span| span.id != token) {
            s.lose();
            return;
        }
        let span = s.active.pop().expect("validated top");
        if s.completed.len() >= MAX_RECEIPTS {
            s.lose();
        } else {
            s.completed.push(span);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn start(text: &[u8]) -> u64 {
        // SAFETY: the slice remains readable for the call.
        unsafe { begin(text.as_ptr(), text.len() as u64) }
    }

    #[test]
    fn nested_and_unwound_invocations_restore_caller_and_reject_stale_tokens() {
        let (_, outer, loss) = record_with_loss(|| {
            let outer = start(b"outer");
            let (_, inner, inner_loss) = record_with_loss(|| {
                let id = start(b"inner");
                end(id);
                id
            });
            assert_eq!(inner_loss, LossReport::Exact(0));
            assert_eq!(inner.len(), 1);
            assert_eq!(inner[0].parent, 0);
            end(inner[0].id); // cannot pop the outer scope
            let abandoned = std::panic::catch_unwind(|| {
                record_with_loss(|| {
                    let _ = start(b"abandoned");
                    panic!("fixture host unwind");
                });
            });
            assert!(abandoned.is_err());
            let child = start(b"child");
            end(child);
            end(outer);
        });
        assert_eq!(loss, LossReport::Exact(1));
        assert_eq!(outer.len(), 2);
        assert_eq!(outer[0].operation, "child");
        assert_eq!(outer[0].parent, outer[1].id);
        assert_eq!(outer[1].operation, "outer");
        assert_eq!(start(b"disabled"), 0);
        let (_, spans, loss) = record_with_loss(|| {});
        assert!(spans.is_empty());
        assert_eq!(loss, LossReport::Exact(0));
    }

    #[test]
    fn bounded_receipts_and_invalid_or_unfinished_spans_count_loss() {
        let (_, spans, loss) = record_with_loss(|| {
            for _ in 0..MAX_RECEIPTS + 1 {
                let id = start(b"ok");
                end(id);
            }
            assert_eq!(start(b"bad\nlabel"), 0);
            assert_eq!(start(&[0xff]), 0);
            let ids: Vec<_> = (0..MAX_DEPTH).map(|_| start(b"depth")).collect();
            assert!(ids.iter().all(|id| *id != 0));
            assert_eq!(start(b"overflow"), 0);
            end(0); // disabled/admission refusal sentinel is not another loss.
        });
        assert_eq!(spans.len(), MAX_RECEIPTS);
        assert_eq!(loss, LossReport::Exact(4 + MAX_DEPTH as u64));
    }

    #[test]
    fn exact_maximum_and_overflow_are_distinct() {
        let (_, _, exact) = record_with_loss(|| {
            RECORDER.with_borrow_mut(|r| r.session.as_mut().unwrap().lost = u64::MAX - 1);
            end(1);
        });
        let (_, _, lower) = record_with_loss(|| {
            RECORDER.with_borrow_mut(|r| r.session.as_mut().unwrap().lost = u64::MAX);
            end(1);
        });
        assert_eq!(exact, LossReport::Exact(u64::MAX));
        assert_eq!(lower, LossReport::AtLeast(u64::MAX));
    }

    #[test]
    fn token_exhaustion_never_wraps_or_reuses() {
        let (_, _, loss) = record_with_loss(|| {
            RECORDER.with_borrow_mut(|r| r.last_id = u64::MAX);
            assert_eq!(start(b"exhausted"), 0);
        });
        assert_eq!(loss, LossReport::Exact(1));
        RECORDER.with_borrow_mut(|r| r.last_id = 0); // test-thread cleanup only
    }

    #[test]
    fn independent_threads_and_invalid_closes_preserve_local_sessions() {
        use std::sync::{Arc, Barrier};
        let rendezvous = Arc::new(Barrier::new(2));
        let threads: Vec<_> = (0..2)
            .map(|thread| {
                let rendezvous = Arc::clone(&rendezvous);
                std::thread::spawn(move || {
                    let (_, spans, loss) = record_with_loss(|| {
                        let parent = start(if thread == 0 { b"left" } else { b"right" });
                        assert_ne!(parent, 0);
                        let child = start(b"child");
                        assert_ne!(child, 0);
                        rendezvous.wait();
                        // Out-of-order close must not retire either active scope.
                        end(parent);
                        end(child);
                        end(parent);
                        // Rejected null and out-of-range lengths must not be read.
                        assert_eq!(unsafe { begin(std::ptr::null(), 1) }, 0);
                        assert_eq!(unsafe { begin(b"x".as_ptr(), 0) }, 0);
                        assert_eq!(unsafe { begin(b"x".as_ptr(), 257) }, 0);
                        rendezvous.wait();
                    });
                    assert_eq!(loss, LossReport::Exact(4));
                    assert_eq!(spans.len(), 2);
                    assert_eq!(spans[0].operation, "child");
                    assert_eq!(spans[0].parent, spans[1].id);
                    assert_eq!(spans[1].parent, 0);
                    assert_eq!(
                        spans[1].operation,
                        if thread == 0 { "left" } else { "right" }
                    );
                    let (_, next, next_loss) = record_with_loss(|| {});
                    assert!(next.is_empty());
                    assert_eq!(next_loss, LossReport::Exact(0));
                })
            })
            .collect();
        for thread in threads {
            thread.join().expect("independent trace thread");
        }
    }
}
