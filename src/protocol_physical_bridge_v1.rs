//! Trusted HOST_ONLY bridge between logical protocol arbitration and exact
//! physical worker receipts. No guest ABI, scheduler or OS reclamation claim.
use crate::physical_receipt_registry_v1::{
    PhysicalReceiptRegistry, Receipt, ReceiptError, Snapshot,
};
use crate::protocol_session_ledger_v1::{
    AwaitSettlement, ClaimReply, Handle, Ledger, Pending, Preparation, Rule, StageReply,
};
#[cfg(feature = "loom")]
use loom::sync::Mutex;
use std::sync::Arc;
#[cfg(not(feature = "loom"))]
use std::sync::Mutex;

#[derive(Debug)]
pub enum Error {
    Logical(&'static str),
    Physical(ReceiptError),
    Unavailable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    InvalidAuthority,
    InvalidTransition,
    RetiredOrdinal,
    Unavailable,
}
#[derive(Debug)]
pub enum Begin {
    Started {
        request: Request,
        receipt: WorkerReceipt,
    },
    PhysicalDenied,
    Rejected {
        reason: Refusal,
        nonstart_acknowledged: bool,
    },
}
#[derive(Debug)]
pub struct Request {
    pending: Arc<Pending>,
    receipt: Receipt,
}
/// Only the trusted physical observer receives this capability. Dropping it
/// does not refund capacity; acknowledgment requires independent join proof.
#[must_use]
#[derive(Debug)]
pub struct WorkerReceipt {
    receipt: Receipt,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CancelIntent {
    Marked,
    NotMarked,
    Unavailable,
    NotAttempted,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settlement {
    pub logical: AwaitSettlement,
    pub physical_intent: CancelIntent,
}

/// Drain result for the two domains owned by this bridge. Not a certificate
/// for actor destruction: scheduler, mailbox, callbacks and other pools are
/// outside this gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drain {
    Open,
    LogicalOutstanding(usize),
    PhysicalOutstanding,
    Drained,
}

pub struct Bridge {
    logical: Ledger,
    physical: PhysicalReceiptRegistry,
    // Serializes enrollment/prepare with sealing. The underlying registries
    // never hold one another's locks; no user callback runs here.
    sealed: Mutex<bool>,
}
impl Bridge {
    pub fn new(
        initial: &str,
        terminal: &str,
        logical_capacity: usize,
        limit: u64,
        graph: Vec<Rule>,
        physical_capacity: usize,
    ) -> Result<Self, Error> {
        Ok(Self {
            logical: Ledger::new(initial, terminal, logical_capacity, limit, graph)
                .map_err(Error::Logical)?,
            physical: PhysicalReceiptRegistry::new(physical_capacity).map_err(Error::Physical)?,
            sealed: Mutex::new(false),
        })
    }
    pub fn open(&self) -> Option<Arc<Handle>> {
        let sealed = self.sealed.lock().ok()?;
        if *sealed {
            return None;
        }
        self.logical.open()
    }
    /// Reserve the physical slot before publishing a pending ticket. A
    /// refusal before prepare leaves the logical ledger untouched. On logical
    /// refusal no worker was published, so non-start is independently known.
    pub fn prepare(&self, h: &Arc<Handle>, request: &str) -> Result<Begin, Error> {
        let sealed = self.sealed.lock().map_err(|_| Error::Unavailable)?;
        if *sealed {
            return Ok(Begin::PhysicalDenied);
        }
        let Some(receipt) = self.physical.enroll().map_err(Error::Physical)? else {
            return Ok(Begin::PhysicalDenied);
        };
        let reason = match self.logical.prepare_arbitrated(h, request) {
            Preparation::Prepared(pending) => {
                return Ok(Begin::Started {
                    request: Request {
                        pending,
                        receipt: receipt.clone(),
                    },
                    receipt: WorkerReceipt { receipt },
                });
            }
            Preparation::InvalidAuthority => Refusal::InvalidAuthority,
            Preparation::InvalidTransition => Refusal::InvalidTransition,
            Preparation::RetiredOrdinal => Refusal::RetiredOrdinal,
            Preparation::Unavailable => Refusal::Unavailable,
        };
        // No worker capability has escaped. Preserve logical disposition even
        // if physical accounting cannot acknowledge the proven non-start.
        let nonstart_acknowledged = self.physical.settle(&receipt).unwrap_or(false);
        Ok(Begin::Rejected {
            reason,
            nonstart_acknowledged,
        })
    }
    pub fn admit(&self, r: &Request) -> bool {
        self.logical.admit(&r.pending)
    }
    pub fn commit(&self, r: &Request) -> bool {
        self.logical.commit(&r.pending)
    }
    pub fn stage_reply(&self, r: &Request, reply: &str) -> StageReply {
        self.logical.stage_reply(&r.pending, reply)
    }
    pub fn claim_reply(&self, r: &Request) -> ClaimReply {
        self.logical.claim_reply(&r.pending)
    }
    pub fn settle_await(&self, r: &Request) -> Settlement {
        let logical = self.logical.settle_await(&r.pending);
        let physical_intent = match logical {
            AwaitSettlement::NotAdmitted
            | AwaitSettlement::OutcomeUnknown
            | AwaitSettlement::Committed
            | AwaitSettlement::DiscardedReply => match self.physical.request_cancel(&r.receipt) {
                Ok(true) => CancelIntent::Marked,
                Ok(false) => CancelIntent::NotMarked,
                Err(_) => CancelIntent::Unavailable,
            },
            AwaitSettlement::InvalidAuthority | AwaitSettlement::Unavailable => {
                CancelIntent::NotAttempted
            }
        };
        Settlement {
            logical,
            physical_intent,
        }
    }
    pub fn abort(&self, h: &Arc<Handle>) -> bool {
        self.logical.abort(h)
    }
    pub fn complete(&self, h: &Arc<Handle>) -> bool {
        self.logical.complete(h)
    }
    /// Trusted join/non-start observer only. Logical outcomes cannot call
    /// this implicitly. A stale/foreign receipt cannot refund a new worker.
    pub fn acknowledge_join(&self, r: &WorkerReceipt) -> Result<bool, ReceiptError> {
        self.physical.settle(&r.receipt)
    }
    pub fn quarantine(&self, r: &WorkerReceipt) -> Result<bool, ReceiptError> {
        self.physical.quarantine(&r.receipt)
    }
    pub fn seal(&self) -> Result<(), Error> {
        let mut sealed = self.sealed.lock().map_err(|_| Error::Unavailable)?;
        *sealed = true;
        self.physical.seal().map_err(Error::Physical)
    }
    /// This is only the physical receipt gate. Actor retirement must also
    /// prove logical authority, mailboxes and other resource domains drained.
    pub fn try_retire_physical(&self) -> Result<bool, ReceiptError> {
        self.physical.try_retire()
    }
    /// After sealing, no method of this bridge can increase the logical slot
    /// count or enroll another receipt. Claim changes pending to owned without
    /// changing the count. Thus sequential checks under the admission gate
    /// cannot observe a false combined drain even with concurrent settlement.
    /// The private ledgers cannot be independently reopened or restarted.
    pub fn try_drain(&self) -> Result<Drain, Error> {
        let sealed = self.sealed.lock().map_err(|_| Error::Unavailable)?;
        if !*sealed {
            return Ok(Drain::Open);
        }
        let live = self.logical.outstanding().ok_or(Error::Unavailable)?;
        if live != 0 {
            return Ok(Drain::LogicalOutstanding(live));
        }
        if !self.physical.try_retire().map_err(Error::Physical)? {
            return Ok(Drain::PhysicalOutstanding);
        }
        Ok(Drain::Drained)
    }
    pub fn physical_snapshot(&self) -> Result<Snapshot, ReceiptError> {
        self.physical.snapshot()
    }
}

/// Host thread adapter; not a production scheduler. Trusted tasks must not
/// delegate physical access to detached children or external devices.
#[cfg(not(feature = "loom"))]
pub enum WorkerBegin {
    Started {
        request: Arc<Request>,
        worker: WorkerJoinHandle,
    },
    PhysicalDenied,
    Rejected {
        reason: Refusal,
        nonstart_acknowledged: bool,
    },
    SpawnFailed {
        error: std::io::Error,
        logical: AwaitSettlement,
        nonstart_acknowledged: bool,
    },
}
#[cfg(not(feature = "loom"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerExit {
    Returned,
    Panicked,
}
#[cfg(not(feature = "loom"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkerJoin {
    pub exit: WorkerExit,
    pub acknowledged: bool,
}
#[cfg(not(feature = "loom"))]
#[must_use]
pub struct WorkerJoinHandle {
    bridge: Arc<Bridge>,
    thread: Option<std::thread::JoinHandle<()>>,
    receipt: Option<WorkerReceipt>,
}
#[cfg(not(feature = "loom"))]
impl Bridge {
    /// Exact physical receipt stays private. Both the join owner and the
    /// running thread pin the bridge; abandonment cannot refund a receipt.
    pub fn spawn_worker(
        self: &Arc<Self>,
        h: &Arc<Handle>,
        name: &str,
        task: impl FnOnce(Arc<Request>) + Send + 'static,
    ) -> Result<WorkerBegin, Error> {
        let (request, receipt) = match self.prepare(h, name)? {
            Begin::PhysicalDenied => return Ok(WorkerBegin::PhysicalDenied),
            Begin::Rejected {
                reason,
                nonstart_acknowledged,
            } => {
                return Ok(WorkerBegin::Rejected {
                    reason,
                    nonstart_acknowledged,
                });
            }
            Begin::Started { request, receipt } => (Arc::new(request), receipt),
        };
        let worker_request = request.clone();
        let worker_bridge = self.clone();
        let spawned = std::thread::Builder::new().spawn(move || {
            let _pin = worker_bridge;
            task(worker_request);
        });
        Ok(self.finish_worker_spawn(request, receipt, spawned))
    }
    // Private post-spawn boundary: only Builder::spawn or deterministic
    // unit-test nonstart injection supplies this result.
    fn finish_worker_spawn(
        self: &Arc<Self>,
        request: Arc<Request>,
        receipt: WorkerReceipt,
        spawned: std::io::Result<std::thread::JoinHandle<()>>,
    ) -> WorkerBegin {
        match spawned {
            Ok(thread) => WorkerBegin::Started {
                request,
                worker: WorkerJoinHandle {
                    bridge: self.clone(),
                    thread: Some(thread),
                    receipt: Some(receipt),
                },
            },
            Err(error) => {
                // No thread started and no request was published.
                let logical = self.settle_await(&request).logical;
                let nonstart_acknowledged = self.acknowledge_join(&receipt).unwrap_or(false);
                if !nonstart_acknowledged {
                    let _ = self.quarantine(&receipt);
                }
                WorkerBegin::SpawnFailed {
                    error,
                    logical,
                    nonstart_acknowledged,
                }
            }
        }
    }
}
#[cfg(not(feature = "loom"))]
impl WorkerJoinHandle {
    /// Consumes the actual join handle. Drop a panic payload before refund,
    /// because its destructor may retain resources. Unwind retains debt.
    pub fn join(mut self) -> Result<WorkerJoin, ReceiptError> {
        let exit = match self.thread.take().expect("owned join handle").join() {
            Ok(()) => WorkerExit::Returned,
            Err(payload) => {
                drop(payload);
                WorkerExit::Panicked
            }
        };
        let acknowledged = self
            .bridge
            .acknowledge_join(self.receipt.as_ref().expect("owned receipt"))?;
        if acknowledged {
            self.receipt.take();
        }
        Ok(WorkerJoin { exit, acknowledged })
    }
}
#[cfg(not(feature = "loom"))]
impl Drop for WorkerJoinHandle {
    fn drop(&mut self) {
        if let Some(receipt) = self.receipt.take() {
            let _ = self.bridge.quarantine(&receipt);
        }
    }
}

#[cfg(all(test, not(feature = "loom")))]
mod spawn_failure_tests {
    use super::*;

    fn bridge(capacity: usize) -> Arc<Bridge> {
        Arc::new(
            Bridge::new(
                "Start",
                "End",
                2,
                8,
                vec![Rule {
                    from: "Start".into(),
                    request: "Read".into(),
                    to: "Start".into(),
                    reply: "Ack".into(),
                }],
                capacity,
            )
            .unwrap(),
        )
    }

    #[test]
    fn constructor_errors_retain_typed_details() {
        assert!(matches!(
            Bridge::new("Start", "End", 0, 8, vec![], 1),
            Err(Error::Logical("invalid bounds"))
        ));
        assert!(matches!(
            Bridge::new("Start", "End", 1, 8, vec![], 0),
            Err(Error::Physical(ReceiptError::Capacity))
        ));
    }

    #[test]
    fn injected_nonstart_returns_exact_receipt_or_quarantines() {
        for peer_failed in [false, true] {
            let b = bridge(2);
            let Begin::Started { request, receipt } =
                b.prepare(&b.open().unwrap(), "Read").unwrap()
            else {
                panic!("prepare");
            };
            if peer_failed {
                let Begin::Started {
                    request: peer,
                    receipt: other,
                } = b.prepare(&b.open().unwrap(), "Read").unwrap()
                else {
                    panic!("peer");
                };
                assert_eq!(b.settle_await(&peer).logical, AwaitSettlement::NotAdmitted);
                assert!(b.quarantine(&other).unwrap());
            }
            b.seal().unwrap();
            // No OS thread is started. Inject failure at the exact production
            // post-spawn boundary rather than exhaust host thread resources.
            let error = std::io::Error::new(std::io::ErrorKind::WouldBlock, "injected nonstart");
            let outcome = b.finish_worker_spawn(Arc::new(request), receipt, Err(error));
            let WorkerBegin::SpawnFailed {
                error,
                logical,
                nonstart_acknowledged,
            } = outcome
            else {
                panic!("expected spawn failure");
            };
            assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock);
            assert_eq!(error.to_string(), "injected nonstart");
            assert_eq!(logical, AwaitSettlement::NotAdmitted);
            assert_eq!(nonstart_acknowledged, !peer_failed);
            let s = b.physical_snapshot().unwrap();
            assert_eq!(
                (s.live, s.cancelled, s.quarantine),
                (0, 0, if peer_failed { 2 } else { 0 })
            );
            assert_eq!(
                b.try_drain().unwrap(),
                if peer_failed {
                    Drain::PhysicalOutstanding
                } else {
                    Drain::Drained
                }
            );
        }
        println!("OWNED_WORKER_NONSTART_PASS cases=2 injected=yes");
    }
}
