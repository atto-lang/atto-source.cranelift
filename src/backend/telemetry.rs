use std::cell::RefCell;

pub(super) const BEGIN: &str = "ores_native_telemetry_span_begin";
pub(super) const END: &str = "ores_native_telemetry_span_end";

pub struct Span {
    pub id: u64,
    pub parent: u64,
    pub operation: String,
}

/// Loss of host trace observations; not an end-to-end completeness claim.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TraceLoss {
    pub count: u64,
    pub lower_bound: bool,
}

impl TraceLoss {
    fn record(&mut self) {
        if let Some(next) = self.count.checked_add(1) {
            self.count = next;
        } else {
            self.lower_bound = true;
        }
    }
}

struct Recorder {
    enabled: bool,
    last_id: u64,
    active: Vec<Span>,
    completed: Vec<Span>,
    loss: TraceLoss,
}

thread_local! {
    static RECORDER: RefCell<Recorder> = const { RefCell::new(Recorder {
        enabled: false, last_id: 0, active: Vec::new(), completed: Vec::new(),
        loss: TraceLoss { count: 0, lower_bound: false },
    }) };
}

pub(super) fn record<T>(run: impl FnOnce() -> T) -> (T, Vec<Span>) {
    let (outcome, completed, _) = record_with_loss(run);
    (outcome, completed)
}

pub(super) fn record_with_loss<T>(run: impl FnOnce() -> T) -> (T, Vec<Span>, TraceLoss) {
    RECORDER.with_borrow_mut(|recorder| {
        assert!(!recorder.enabled, "nested host trace sessions are unsupported");
        recorder.active.clear();
        recorder.completed.clear();
        recorder.loss = TraceLoss::default();
        recorder.enabled = true;
    });
    // Cleanup on a Rust host unwind as well as ordinary return. This does
    // not promise recovery from a native trap or process abort.
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            RECORDER.with_borrow_mut(|recorder| {
                recorder.enabled = false;
                recorder.active.clear();
                recorder.completed.clear();
            });
        }
    }
    let _reset = Reset;
    let outcome = run();
    let (completed, loss) = RECORDER.with_borrow_mut(|recorder| {
        // Unclosed scopes are not silently reported as completed spans.
        for _ in 0..recorder.active.len() {
            recorder.loss.record();
        }
        recorder.active.clear();
        (std::mem::take(&mut recorder.completed), recorder.loss)
    });
    (outcome, completed, loss)
}

/// The trusted JIT compiler supplies a readable immutable literal range.
pub(super) unsafe extern "C" fn begin(operation: *const u8, length: u64) -> u64 {
    RECORDER.with_borrow_mut(|recorder| {
        if !recorder.enabled {
            return 0;
        }
        if recorder.active.len() == 64
            || operation.is_null()
            || !(1..=256).contains(&length)
        {
            recorder.loss.record();
            return 0;
        }
        let Some(id) = recorder.last_id.checked_add(1) else {
            recorder.loss.record();
            return 0;
        };
        // SAFETY: the only bound callers are compiler-generated native
        // functions with a statically defined literal and exact byte length.
        let bytes = unsafe { std::slice::from_raw_parts(operation, length as usize) };
        let Ok(operation) = std::str::from_utf8(bytes) else {
            recorder.loss.record();
            return 0;
        };
        let parent = recorder.active.last().map_or(0, |span| span.id);
        recorder.last_id = id;
        recorder.active.push(Span {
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
        if !recorder.enabled {
            return;
        }
        if let Some(span) = recorder.active.pop_if(|span| span.id == token) {
            if recorder.completed.len() < 1024 {
                recorder.completed.push(span);
            } else {
                recorder.loss.record();
            }
        } else {
            recorder.loss.record();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span() -> u64 {
        let name = b"scope";
        // SAFETY: immutable static literal, exact length.
        unsafe { begin(name.as_ptr(), name.len() as u64) }
    }

    #[test]
    fn loss_report_bounds_and_session_cleanup() {
        let (_, spans, loss) = record_with_loss(|| {
            for _ in 0..1025 {
                let token = span();
                assert_ne!(token, 0);
                end(token);
            }
            let unclosed = span();
            assert_ne!(unclosed, 0);
        });
        assert_eq!(spans.len(), 1024);
        assert_eq!(loss, TraceLoss { count: 2, lower_bound: false });
        let (_, spans, loss) = record_with_loss(|| {
            let token = span();
            end(token);
        });
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].parent, 0);
        assert_eq!(loss, TraceLoss::default());
    }

    #[test]
    fn exact_max_and_overflow_are_distinct() {
        let mut loss = TraceLoss { count: u64::MAX - 1, lower_bound: false };
        loss.record();
        assert_eq!(loss, TraceLoss { count: u64::MAX, lower_bound: false });
        loss.record();
        assert_eq!(loss, TraceLoss { count: u64::MAX, lower_bound: true });
        loss.record();
        assert_eq!(loss, TraceLoss { count: u64::MAX, lower_bound: true });
    }

    #[test]
    fn host_unwind_does_not_leak_session() {
        let outcome = std::panic::catch_unwind(|| record_with_loss(|| {
            assert_ne!(span(), 0);
            panic!("synthetic host unwind");
        }));
        assert!(outcome.is_err());
        let (_, spans, loss) = record_with_loss(|| {
            let token = span();
            end(token);
        });
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].parent, 0);
        assert_eq!(loss, TraceLoss::default());
    }
}
