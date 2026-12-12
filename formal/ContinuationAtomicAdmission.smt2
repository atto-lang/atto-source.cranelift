; Abstract versioned atomic admission word; integer fields, no actual packing.
; Each successful CAS increments version, including close and refund.
; Refund authority is assumed external; no runtime or memory-order proof.
(set-logic QF_LIA)
(declare-const capacity Int)
(declare-const limit Int)
(declare-const count Int)
(declare-const version Int)
(declare-const closed Bool)
(declare-const snapshotCount Int)
(declare-const snapshotVersion Int)
(declare-const snapshotClosed Bool)
(declare-const op Int)
(declare-const otherOp Int)
(define-fun inv ((n Int) (v Int)) Bool (and (<= 0 n capacity) (<= 0 v limit)))
(assert (and (>= capacity 0) (> limit 0) (inv count version)))
; op 0 allocate, 1 authorized refund, 2 close; other operations denied.
(define-fun legal ((k Int) (n Int) (c Bool)) Bool
  (or (and (= k 0) (not c) (< n capacity)) (and (= k 1) (> n 0)) (and (= k 2) (not c))))
(define-fun commit ((k Int) (n Int) (v Int) (c Bool) (sn Int) (sv Int) (sc Bool)) Bool
  (and (= n sn) (= v sv) (= c sc) (< v limit) (legal k n c)))
(define-fun next-count ((k Int) (n Int) (ok Bool)) Int
  (ite ok (+ n (ite (= k 0) 1 (ite (= k 1) (- 1) 0))) n))
(define-fun next-version ((v Int) (ok Bool)) Int (ite ok (+ v 1) v))
(define-fun next-closed ((k Int) (c Bool) (ok Bool)) Bool (or c (and ok (= k 2))))
(define-fun accepted () Bool (commit op count version closed snapshotCount snapshotVersion snapshotClosed))
(define-fun n1 () Int (next-count op count accepted))
(define-fun v1 () Int (next-version version accepted))
(define-fun c1 () Bool (next-closed op closed accepted))
; Second contender uses the same observed snapshot; a retry uses a fresh one.
(define-fun competing () Bool (commit otherOp n1 v1 c1 snapshotCount snapshotVersion snapshotClosed))
(define-fun refreshed () Bool (commit otherOp n1 v1 c1 n1 v1 c1))
(define-fun n2 () Int (next-count otherOp n1 refreshed))
(define-fun v2 () Int (next-version v1 refreshed))
(define-fun c2 () Bool (next-closed otherOp c1 refreshed))
; 1-5 initial state, inductive safety, failure atomicity, version update, stale rejection.
(push) (assert (not (inv 0 0))) (check-sat) (pop)
(push) (assert (not (inv n1 v1))) (check-sat) (pop)
(push) (assert (not accepted)) (assert (or (distinct n1 count) (distinct v1 version) (distinct c1 closed))) (check-sat) (pop)
(push) (assert accepted) (assert (distinct v1 (+ version 1))) (check-sat) (pop)
(push) (assert (distinct snapshotVersion version)) (assert accepted) (check-sat) (pop)
; 6-11 same-snapshot contenders, full/empty/closed, monotonic close, exhaustion.
(push) (assert accepted) (assert competing) (check-sat) (pop)
(push) (assert (= op 0)) (assert (= count capacity)) (assert accepted) (check-sat) (pop)
(push) (assert (= op 1)) (assert (= count 0)) (assert accepted) (check-sat) (pop)
(push) (assert (= op 0)) (assert closed) (assert accepted) (check-sat) (pop)
(push) (assert closed) (assert (not c1)) (check-sat) (pop)
(push) (assert (= version limit)) (assert accepted) (check-sat) (pop)
; 12-15 fresh retry equivalence, two-step safety, count delta, close persists.
(push) (assert (distinct refreshed (and (< v1 limit) (legal otherOp n1 c1)))) (check-sat) (pop)
(push) (assert (not (inv n2 v2))) (check-sat) (pop)
(push) (assert (distinct n2 (+ count (ite (and accepted (= op 0)) 1 0) (- (ite (and accepted (= op 1)) 1 0)) (ite (and refreshed (= otherOp 0)) 1 0) (- (ite (and refreshed (= otherOp 1)) 1 0))))) (check-sat) (pop)
(push) (assert c1) (assert (not c2)) (check-sat) (pop)
; 16-21 nonvacuity: contention, retry, stale version with same count and close,
; close/refund ordering, exhaustion, capacity zero.
(push) (assert (= op 0)) (assert (= otherOp 0)) (assert accepted) (assert (not competing)) (check-sat) (pop)
(push) (assert (= op 0)) (assert (= otherOp 0)) (assert accepted) (assert refreshed) (check-sat) (pop)
(push) (assert (= snapshotCount count)) (assert (= snapshotClosed closed)) (assert (< snapshotVersion version)) (assert (legal op count closed)) (assert (< version limit)) (assert (not accepted)) (check-sat) (pop)
(push) (assert (= op 2)) (assert (= otherOp 1)) (assert accepted) (assert refreshed) (assert c2) (check-sat) (pop)
(push) (assert accepted) (assert (= v1 limit)) (assert (not refreshed)) (check-sat) (pop)
(push) (assert (= capacity 0)) (assert (= op 0)) (assert (not accepted)) (check-sat) (pop)
