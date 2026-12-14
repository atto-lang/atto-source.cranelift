; MODEL_ONLY: one unary FileSession endpoint, one mutable loan, serialized steps.
; No concurrent runtime, transport authentication, liveness, or compiler refinement.
; phase: 0=ready, 1=admitted, 2=committed, 3=aborted, 4=done.
; protocol states: 0=unopened, 1=opened, 2=closed.
; request/reply pairs: 0=open, 1=read, 2=close; -1=no pending obligation.
(set-logic ALL)
(declare-const phase Int)
(declare-const client Int)
(declare-const server Int)
(declare-const pending Int)
(declare-const loan Bool)
(declare-const epoch (_ BitVec 64))
(declare-const seq (_ BitVec 64))
; action: 0=borrow, 1=release, 2=prepare+admit, 3=commit,
; 4=reply, 5=cancel, 6=finish, 7=restart, 8=abort ready.
(declare-const op Int)
(declare-const msg Int)
(declare-const presented_epoch (_ BitVec 64))
(declare-const presented_seq (_ BitVec 64))
(define-fun max64 () (_ BitVec 64) #xffffffffffffffff)
(define-fun valid-state ((s Int)) Bool (and (<= 0 s) (<= s 2)))
(define-fun legal ((s Int) (m Int)) Bool
  (or (and (= s 0) (= m 0)) (and (= s 1) (or (= m 1) (= m 2)))))
(define-fun dst ((m Int)) Int (ite (= m 2) 2 1))
(define-fun invariant ((p Int) (c Int) (s Int) (m Int) (l Bool)
                       (e (_ BitVec 64)) (q (_ BitVec 64))) Bool
  (and (<= 0 p) (<= p 4) (valid-state c) (valid-state s)
       (distinct e #x0000000000000000)
       (=> l (= p 0))
       (=> (= p 0) (= c s))
       (=> (= p 1) (and (= c s) (legal c m)))
       (=> (= p 2) (and (legal c m) (= s (dst m))))
       (=> (or (= p 1) (= p 2)) (distinct q #x0000000000000000))
       (=> (or (= p 0) (= p 3) (= p 4)) (= m (- 1)))
       (=> (= p 4) (and (= c 2) (= s 2)))))
(define-fun auth () Bool (and (= presented_epoch epoch) (= presented_seq seq)))
(define-fun borrow-ok () Bool (and (= op 0) (= phase 0) (not loan)))
(define-fun release-ok () Bool (and (= op 1) (= phase 0) loan))
(define-fun admit-ok () Bool (and (= op 2) (= phase 0) (not loan) (legal client msg) (distinct seq max64)))
(define-fun commit-ok () Bool (and (= op 3) (= phase 1) auth (= msg pending)))
(define-fun reply-ok () Bool (and (= op 4) (= phase 2) auth (= msg pending)))
(define-fun cancel-ok () Bool (and (= op 5) (or (= phase 1) (= phase 2)) auth))
(define-fun finish-ok () Bool (and (= op 6) (= phase 0) (= client 2) (not loan)))
(define-fun restart-ok () Bool (and (= op 7) (or (= phase 3) (= phase 4)) (distinct epoch max64)))
(define-fun abort-ok () Bool (and (= op 8) (= phase 0) (not loan)))
(define-fun next_phase () Int
  (ite admit-ok 1 (ite commit-ok 2 (ite (or reply-ok restart-ok) 0
    (ite (or cancel-ok abort-ok) 3 (ite finish-ok 4 phase))))))
(define-fun next_client () Int (ite restart-ok 0 (ite reply-ok server client)))
(define-fun next_server () Int (ite restart-ok 0 (ite commit-ok (dst pending) server)))
(define-fun next_pending () Int (ite admit-ok msg (ite (or reply-ok cancel-ok restart-ok) (- 1) pending)))
(define-fun next_loan () Bool (ite borrow-ok true (ite release-ok false loan)))
(define-fun next_epoch () (_ BitVec 64) (ite restart-ok (bvadd epoch #x0000000000000001) epoch))
(define-fun next_seq () (_ BitVec 64) (ite restart-ok #x0000000000000000 (ite admit-ok (bvadd seq #x0000000000000001) seq)))
(define-fun unchanged () Bool
  (and (= next_phase phase) (= next_client client) (= next_server server)
       (= next_pending pending) (= next_loan loan) (= next_epoch epoch) (= next_seq seq)))
(define-fun accepted () Bool (or borrow-ok release-ok admit-ok commit-ok reply-ok cancel-ok finish-ok restart-ok abort-ok))
; 1. Initial state satisfies invariant.
(push) (assert (not (invariant 0 0 0 (- 1) false #x0000000000000001 #x0000000000000000))) (check-sat) (pop)
(assert (invariant phase client server pending loan epoch seq))
; 2. Inductive preservation over every event and full-width identity.
(push) (assert (not (invariant next_phase next_client next_server next_pending next_loan next_epoch next_seq))) (check-sat) (pop)
; 3. Reject stale commit/reply/cancel with complete stutter.
(push) (assert (and (or (= op 3) (= op 4) (= op 5)) (or (distinct presented_epoch epoch) (distinct presented_seq seq)) (not unchanged))) (check-sat) (pop)
; 4. No transport admission with a mutable loan, even if request is legal.
(push) (assert (and (= op 2) loan (not unchanged))) (check-sat) (pop)
; 5. No advancement on admission, including self-loop requests.
(push) (assert (and admit-ok (or (distinct next_client client) (distinct next_server server) (distinct next_phase 1)))) (check-sat) (pop)
; 6. No reply before server commit; wrong nominal reply stutters.
(push) (assert (and (= op 4) (or (distinct phase 2) (distinct msg pending)) (not unchanged))) (check-sat) (pop)
; 7. Accepted reply publishes exactly committed legal successor and settles debt.
(push) (assert (and reply-ok (or (not (legal client pending)) (distinct next_client (dst pending)) (distinct next_server server) (distinct next_pending (- 1)) (distinct next_phase 0)))) (check-sat) (pop)
; 8. Cancellation cannot mint client authority or change the committed state.
(push) (assert (and cancel-ok (or (distinct next_phase 3) (distinct next_client client) (distinct next_server server) (distinct next_pending (- 1))))) (check-sat) (pop)
; 9. No early normal finish.
(push) (assert (and (= op 6) (or (distinct phase 0) (distinct client 2) loan) (not unchanged))) (check-sat) (pop)
; 10. In one epoch sequence never decreases; each admission strictly increases it.
(push) (assert (or (and (= next_epoch epoch) (bvult next_seq seq)) (and admit-ok (not (bvugt next_seq seq))))) (check-sat) (pop)
; 11. Each restart strictly increases epoch; an exhausted identity cannot be reused.
(push) (assert (or (and restart-ok (not (bvugt next_epoch epoch))) (and (= op 7) (= epoch max64) (not unchanged)))) (check-sat) (pop)
; 12. Every rejected event leaves all modeled fields intact.
(push) (assert (and (not accepted) (not unchanged))) (check-sat) (pop)
; Non-vacuity witnesses for the major paths and exhausted/stale denial.
(push) (assert (and admit-ok (= client 0) (= msg 0))) (check-sat) (pop)
(push) (assert (and admit-ok (= client 1) (= msg 1))) (check-sat) (pop)
(push) (assert (and reply-ok (= pending 2))) (check-sat) (pop)
(push) (assert (and cancel-ok (= phase 2))) (check-sat) (pop)
(push) (assert finish-ok) (check-sat) (pop)
(push) (assert restart-ok) (check-sat) (pop)
(push) (assert (and (= op 2) (= phase 0) (= client 1) (= msg 1) (not loan) (= seq max64) unchanged (not accepted))) (check-sat) (pop)
(push) (assert (and (= op 4) (= phase 2) (= msg pending) (distinct presented_epoch epoch) (= presented_seq seq) unchanged (not accepted))) (check-sat) (pop)
