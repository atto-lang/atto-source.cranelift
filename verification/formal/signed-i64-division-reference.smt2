; Mathematical signed 64-bit quotient/remainder reference, not LLVM refinement.
; Assume a nonzero divisor and a nonnegative magnitude decomposition.
(set-logic QF_NIA)
(set-option :timeout 5000)
(declare-const x Int)
(declare-const y Int)
(declare-const q Int)
(declare-const r Int)
(declare-const q2 Int)
(declare-const r2 Int)
(define-fun M () Int 9223372036854775808)
(define-fun abs ((a Int)) Int (ite (< a 0) (- a) a))
(define-fun word ((a Int)) Bool (and (<= (- M) a) (< a M)))
(define-fun pre () Bool (and (word x) (word y) (distinct y 0) (>= q 0) (>= r 0) (< r (abs y)) (= (abs x) (+ (* q (abs y)) r))))
(define-fun Q () Int (ite (= (< x 0) (< y 0)) q (- q)))
(define-fun R () Int (ite (< x 0) (- r) r))
; 1: signed decomposition is correct.
(push) (assert pre) (assert (distinct x (+ (* Q y) R))) (check-sat) (pop)
; 2: remainder magnitude and sign.
(push) (assert pre) (assert (or (>= (abs R) (abs y)) (and (distinct R 0) (distinct (< R 0) (< x 0))))) (check-sat) (pop)
; 3: only MIN/-1 yields an unrepresentable quotient.
(push) (assert pre) (assert (distinct (not (word Q)) (and (= x (- M)) (= y (- 1))))) (check-sat) (pop)
; 4: quotient/remainder are unique under the Euclidean magnitude constraints.
(push) (assert pre) (assert (>= q2 0)) (assert (>= r2 0)) (assert (< r2 (abs y))) (assert (= (abs x) (+ (* q2 (abs y)) r2))) (assert (or (distinct q q2) (distinct r r2))) (check-sat) (pop)
; 5: admitted quotient with remainder always has representable remainder.
(push) (assert pre) (assert (not (word R))) (check-sat) (pop)
; Negative witnesses: floor instead of truncation, lost overflow, zero denominator unconstrained.
(push) (assert pre) (assert (= x (- 7))) (assert (= y 3)) (assert (distinct Q (- 3))) (check-sat) (pop)
(push) (assert pre) (assert (= x (- M))) (assert (= y (- 1))) (assert (= Q M)) (check-sat) (pop)
(push) (assert (= x 0)) (assert (= y 0)) (assert (= x (+ (* q y) r))) (assert (distinct q 0)) (check-sat) (pop)
