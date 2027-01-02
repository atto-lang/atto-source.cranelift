; Signed remainder normalization: abstract mathematical integer model.
; Assumes the native remainder r already satisfies -abs(d) < r < abs(d).
; Does not prove the native srem instruction or source-to-IR refinement.
; Replay: z3 verification/linked-integer-normalization.smt2
; Expected: unsat unsat unsat unsat unsat sat sat
(set-option :timeout 5000)
(declare-const d Int)
(declare-const r Int)
(define-fun mag () Int (ite (> d 0) d (- d)))
(define-fun m () Int (ite (< r 0) (+ r mag) r))
(assert (and (<= (- 9223372036854775808) d) (<= d 9223372036854775807) (not (= d 0))))
(assert (and (< (- mag) r) (< r mag)))
; Modulus range, signed-i64 representability, and normalization identity.
(push) (assert (or (< m 0) (>= m mag))) (check-sat) (pop)
(push) (assert (or (< m (- 9223372036854775808)) (> m 9223372036854775807))) (check-sat) (pop)
(push) (assert (not (or (= m r) (= m (+ r mag))))) (check-sat) (pop)
; Preserve nonnegative remainder; normalize negative remainder exactly once.
(push) (assert (and (>= r 0) (not (= m r)))) (check-sat) (pop)
(push) (assert (and (< r 0) (not (= m (+ r mag))))) (check-sat) (pop)
; Mutation witnesses: omitted normalization and adding a negative divisor.
(push) (assert (< r 0)) (check-sat) (pop)
(push) (assert (and (< d 0) (< r 0) (< (+ r d) 0))) (check-sat) (pop)
