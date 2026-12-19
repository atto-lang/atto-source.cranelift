; Q31 canonical finish: order, saturation, and quantization error.
; Mathematical integer model, not implementation refinement.
(set-logic QF_LIA)
(define-fun B () Int 2147483648)
(define-fun min32 () Int (- B))
(define-fun max32 () Int (- B 1))
(define-fun valid ((h Int) (r Int) (n Int)) Bool
 (and (<= 0 n) (<= n 65536) (<= 0 r) (< r B)
      (<= (* (- 2147483647) n) h) (<= h (* B n))
      (or (< h (* B n)) (= r 0))))
(define-fun exact ((h Int) (r Int)) Int (+ (* B h) r))
(define-fun trunc ((h Int) (r Int)) Int (+ h (ite (and (< h 0) (> r 0)) 1 0)))
(define-fun clamp ((q Int)) Int (ite (< q min32) min32 (ite (> q max32) max32 q)))
(define-fun finish ((h Int) (r Int)) Int (clamp (trunc h r)))
(declare-const h Int)(declare-const r Int)(declare-const n Int)
(declare-const j Int)(declare-const s Int)(declare-const m Int)
(assert (valid h r n))(assert (valid j s m))
; 1. Monotonicity before and after saturation.
(push)(assert (<= (exact h r) (exact j s)))(assert (> (finish h r) (finish j s)))(check-sat)(pop)
; 2. Unsaturated quantization error is strictly less than one output unit.
(push)(assert (<= min32 (trunc h r)))(assert (<= (trunc h r) max32))
(assert (or (>= (- (exact h r) (* B (finish h r))) B)
            (<= (- (exact h r) (* B (finish h r))) (- B))))(check-sat)(pop)
; 3. Rounding never reverses the sign of a nonzero result.
(push)(assert (or (and (> (exact h r) 0) (< (finish h r) 0))
                  (and (< (exact h r) 0) (> (finish h r) 0))))(check-sat)(pop)
; 4. Exact representable integer values round without loss.
(push)(assert (= r 0))(assert (<= min32 h))(assert (<= h max32))
(assert (distinct (finish h r) h))(check-sat)(pop)
; 5. Positive saturation threshold is B * B.
(push)(assert (distinct (>= (trunc h r) B) (>= (exact h r) (* B B))))(check-sat)(pop)
; 6. Negative saturation threshold is -(B+1)*B, not -B*B.
(push)(assert (distinct (< (trunc h r) min32) (<= (exact h r) (* (- 2147483649) B))))(check-sat)(pop)
; 7. Positive saturation reachable.
(push)(assert (> (trunc h r) max32))(check-sat)(pop)
; 8. Negative saturation reachable.
(push)(assert (< (trunc h r) min32))(check-sat)(pop)
; 9. Mutant floor instead of truncation has a counterexample.
(push)(assert (distinct (clamp h) (finish h r)))(check-sat)(pop)
; 10. Mutant clamp to max32+1 has a counterexample.
(push)(assert (> (trunc h r) max32))(assert (distinct B (finish h r)))(check-sat)(pop)
