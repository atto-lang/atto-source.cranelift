; Positive magnitudes and truncation-toward-zero division, abstract model.
(set-logic QF_NIA)
(set-option :timeout 10000)
(declare-const a Int)
(declare-const b Int)
(declare-const d Int)
(declare-const e Int)
(declare-const q Int)
(declare-const s Int)
(declare-const r Int)
(declare-const t Int)
(assert (and (>= a 0) (>= b 0) (> d 0) (> e 0) (>= q 0) (>= s 0)
             (<= 0 r) (< r d) (<= 0 t) (< t e)
             (= a (+ (* q d) r)) (= b (+ (* s e) t))))
; Quotient is monotonic in the nonnegative numerator for a fixed divisor.
(push)(assert (= d e))(assert (<= a b))(assert (> q s))(check-sat)(pop)
; Quotient is antitone in the positive divisor for a fixed numerator.
(push)(assert (= a b))(assert (<= d e))(assert (< q s))(check-sat)(pop)
; Controls: reversed monotonicity is not a sound bound.
(push)(assert (= a 1))(assert (= b 4))(assert (= d 2))(assert (= e 2))(assert (< q s))(check-sat)(pop)
(push)(assert (= a 4))(assert (= b 4))(assert (= d 1))(assert (= e 2))(assert (> q s))(check-sat)(pop)
