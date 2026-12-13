; Local induction obligations for forward-only block graphs, nonnegative costs.
; Each block cost includes its terminator. Invocation cost is added once.
; Child maxima are assumed sound and attained (reverse topological induction).
; This is a mathematical model, not a proof of Java or emitted native code.
(set-logic QF_LIA)
(declare-const c Int)
(declare-const l Int)
(declare-const r Int)
(declare-const p Int)
(declare-const q Int)
(declare-const rem Int)
(define-fun max2 ((a Int) (b Int)) Int (ite (>= a b) a b))
(assert (and (>= c 1) (>= l 0) (>= r 0)))
; 1. Return base: exactly the local cost.
(push)
(assert (= p c))
(assert (not (= p c)))
(check-sat)
(pop)
; 2. Jump soundness: a child path cannot exceed local + child maximum.
(push)
(assert (and (>= p 0) (<= p l)))
(assert (> (+ c p) (+ c l)))
(check-sat)
(pop)
; 3. Jump witness: an attained child maximum yields the computed cost.
(push)
(assert (= p l))
(assert (not (= (+ c p) (+ c l))))
(check-sat)
(pop)
; 4. Branch soundness: either successor path is bounded by the recurrence.
(push)
(assert (and (>= p 0) (<= p l) (>= q 0) (<= q r)))
(assert (or (> (+ c p) (+ c (max2 l r))) (> (+ c q) (+ c (max2 l r)))))
(check-sat)
(pop)
; 5. Branch witness: choose a child attaining the larger maximum.
(push)
(assert (and (= p l) (= q r)))
(assert (and (not (= (+ c p) (+ c (max2 l r)))) (not (= (+ c q) (+ c (max2 l r))))))
(check-sat)
(pop)
; 6. Remaining inventory upper bound (both successors are forward-only).
(push)
(assert (and (>= rem 0) (<= l rem) (<= r rem) (<= (+ c rem) 256)))
(assert (> (+ 1 c (max2 l r)) 257))
(check-sat)
(pop)
; Negative control A: summing mutually exclusive children is not exact.
(push)
(assert (and (= c 1) (= l 1) (= r 1)))
(assert (> (+ c l r) (+ c (max2 l r))))
(check-sat)
(pop)
; Negative control B: omitting local terminator can underestimate a path.
(push)
(assert (and (= c 1) (= l 1) (= p l)))
(assert (> (+ c p) (+ (- c 1) l)))
(check-sat)
(pop)
