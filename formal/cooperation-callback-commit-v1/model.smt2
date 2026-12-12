; Serialized host meter: commit charge and phase before callback entry.
; Models attempted callback invocations, not scheduler completion or preemption.
(set-logic QF_LIA)
(declare-const I Int)
(declare-const M Int)
(declare-const p Int)
(declare-const c Int)
(declare-const w Int)
(declare-const calls Int)
(declare-const busy Bool)
(declare-const event Int) ; 0 charge, 1 redispatch, 2 callback return, 3 callback throw
(define-fun valid () Bool (and (or (= I 128) (= I 512)) (or (= M 18446744073709551615) (= M 9007199254740991)) (<= 0 p) (< p I) (<= 0 c) (<= c M) (>= calls 0) (<= 0 event) (<= event 3)))
(define-fun admitted () Bool (and (= event 0) (not busy) (<= 1 w) (<= w I)))
(define-fun reset () Bool (and (= event 1) (not busy)))
(define-fun finish () Bool (and busy (or (= event 2) (= event 3))))
(define-fun due () Bool (and admitted (>= (+ p w) I)))
(define-fun p2 () Int (ite admitted (ite due (- (+ p w) I) (+ p w)) p))
(define-fun c2 () Int (ite reset 0 (ite admitted (ite (> (+ c w) M) M (+ c w)) c)))
(define-fun calls2 () Int (ite due (+ calls 1) calls))
(define-fun busy2 () Bool (ite finish false (or busy due)))
(assert valid)
; State bounds inductive.
(push) (assert (not (and (<= 0 p2) (< p2 I) (<= 0 c2) (<= c2 M) (>= calls2 0)))) (check-sat) (pop)
; Reentrant charge and redispatch cannot alter any state.
(push) (assert busy) (assert (or (= event 0) (= event 1))) (assert (not (and (= p2 p) (= c2 c) (= calls2 calls) busy2))) (check-sat) (pop)
; Invalid charge is side-effect free.
(push) (assert (= event 0)) (assert (or (< w 1) (> w I))) (assert (not (and (= p2 p) (= c2 c) (= calls2 calls) (= busy2 busy)))) (check-sat) (pop)
; Callback entry implies charge and phase already committed, exactly one attempt.
(push) (assert due) (assert (not (and busy2 (= p2 (- (+ p w) I)) (= c2 (ite (> (+ c w) M) M (+ c w))) (= calls2 (+ calls 1))))) (check-sat) (pop)
; Normal and throwing exits clear the fence, never roll back accounting or replay.
(push) (assert finish) (assert (not (and (not busy2) (= p2 p) (= c2 c) (= calls2 calls)))) (check-sat) (pop)
; Redispatch preserves task phase and attempted callback ledger.
(push) (assert reset) (assert (not (and (= p2 p) (= c2 0) (= calls2 calls) (not busy2)))) (check-sat) (pop)
; Every invocation is tied to a single admitted boundary.
(push) (assert (not (= (- calls2 calls) (ite due 1 0)))) (check-sat) (pop)
; Mutation witnesses: resetting phase on redispatch; accepting reentrant work;
; rolling back phase on exception; failing to clear busy after exception.
(push) (assert reset) (assert (> p 0)) (assert (distinct 0 p2)) (check-sat) (pop)
(push) (assert busy) (assert (= event 0)) (assert (<= 1 w)) (assert (<= w I)) (assert (distinct (ite (>= (+ p w) I) (- (+ p w) I) (+ p w)) p2)) (check-sat) (pop)
(push) (assert busy) (assert (= event 3)) (assert (> p 0)) (assert (distinct 0 p2)) (check-sat) (pop)
(push) (assert busy) (assert (= event 3)) (assert (distinct busy busy2)) (check-sat) (pop)
; Nonvacuity: both callback entry and exception exit can occur.
(push) (assert due) (check-sat) (pop)
(push) (assert finish) (assert (= event 3)) (check-sat) (pop)
