; Finite dense loan-table scan, over a stable snapshot; arbitrary size N.
; Move denies loans of root; suspend denies every active loan.
; -1 denotes idle. No implementation, sparse enumeration, or concurrent
; snapshot/commit linearization proof. Index arithmetic is mathematical Int.
(set-logic QF_AUFLIA)
(set-option :timeout 10000)
(declare-const owners (Array Int Int))
(declare-const N Int)
(declare-const k Int)
(declare-const i Int)
(declare-const witness Int)
(declare-const root Int)
(declare-const suspend Bool)
(declare-const deny Bool)
(assert (and (>= N 0) (<= 0 k N) (>= root 0)))
(define-fun conflict ((j Int)) Bool
  (ite suspend (>= (select owners j) 0) (= (select owners j) root)))
(define-fun next-deny () Bool (or deny (conflict k)))
(define-fun next-witness () Int (ite deny witness k))
; Invariant: a clear prefix contains no conflict at any observed index i.
; A denied prefix has an actual conflicting witness in [0,k).
; Base case: empty prefix is clear, so no in-range conflict is possible.
(push)
(assert (= k 0)) (assert (not deny))
(assert (and (<= 0 i) (< i k) (conflict i)))
(check-sat) ; unsat
(pop)
; Base case: an empty prefix cannot carry a valid denial witness.
(push)
(assert (= k 0))
(assert (and (<= 0 witness) (< witness k) (conflict witness)))
(check-sat) ; unsat
(pop)
; Step: clear prefix at arbitrary i remains clear after one element.
(push)
(assert (< k N))
(assert (=> (and (not deny) (<= 0 i) (< i k)) (not (conflict i))))
(assert (not next-deny))
(assert (and (<= 0 i) (< i (+ k 1)) (conflict i)))
(check-sat) ; unsat
(pop)
; Step: denial carries a valid witness, whether old or newly discovered.
(push)
(assert (< k N))
(assert (=> deny (and (<= 0 witness) (< witness k) (conflict witness))))
(assert next-deny)
(assert (not (and (<= 0 next-witness) (< next-witness (+ k 1)) (conflict next-witness))))
(check-sat) ; unsat
(pop)
; Denial is sticky; a later idle slot cannot erase earlier evidence.
(push)
(assert deny) (assert (not next-deny))
(check-sat) ; unsat
(pop)
; Rank decreases exactly by one for every admitted scan step.
(push)
(assert (< k N))
(assert (not (and (>= (- N (+ k 1)) 0) (< (- N (+ k 1)) (- N k)))))
(check-sat) ; unsat
(pop)
; Completed clear scan entails the per-slot admission premise.
(push)
(assert (= k N)) (assert (not deny))
(assert (=> (and (not deny) (<= 0 i) (< i k)) (not (conflict i))))
(assert (and (<= 0 i) (< i N) (conflict i)))
(check-sat) ; unsat
(pop)
; Completed denied scan cannot be a clean table (at its witness).
(push)
(assert (= k N)) (assert deny)
(assert (=> deny (and (<= 0 witness) (< witness k) (conflict witness))))
(assert (=> (and (<= 0 witness) (< witness N)) (not (conflict witness))))
(check-sat) ; unsat
(pop)
; Witness: unrelated active loan permits move but would deny suspension.
(push)
(assert (not suspend)) (assert (= k 0)) (assert (= N 1)) (assert (not deny))
(assert (>= (select owners k) 0)) (assert (not (= (select owners k) root)))
(assert (not next-deny))
(check-sat) ; sat
(pop)
; Witness: final slot can newly deny a suspension.
(push)
(assert suspend) (assert (= (+ k 1) N)) (assert (not deny))
(assert (>= (select owners k) 0)) (assert next-deny)
(check-sat) ; sat
(pop)
; Mutation: skip last slot; a real conflict then escapes a clear prefix.
(push)
(assert (= N 1)) (assert (= k 0)) (assert (not deny)) (assert (conflict k))
(check-sat) ; sat
(pop)
; Mutation: overwrite deny with current conflict, forgetting a prior loan.
(push)
(assert (< k N)) (assert deny)
(assert (and (<= 0 witness) (< witness k) (conflict witness)))
(assert (not (conflict k)))
(check-sat) ; sat
(pop)
; Mutation: reuse a clear snapshot after a new conflicting loan is published.
(push)
(assert (= N 1)) (assert (= k N)) (assert (= i 0)) (assert (not deny)) (assert (not (conflict i)))
(assert (= (select (store owners i root) i) root))
(check-sat) ; sat
(pop)
