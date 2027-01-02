; Abstract truncation-toward-zero quotient/remainder model; no lowering claim.
(set-logic QF_NIA)
(set-option :timeout 5000)
(declare-const a Int)
(declare-const b Int)
(declare-const q Int)
(declare-const r Int)
(define-fun abs ((v Int)) Int (ite (< v 0) (- v) v))
(define-fun fits ((v Int)) Bool (and (<= (- 2147483648) v) (<= v 2147483647)))
(define-fun quotient () Int (ite (= (< a 0) (< b 0)) q (- q)))
(define-fun remainder () Int (ite (< a 0) (- r) r))
(assert (and (fits a) (fits b) (distinct b 0) (>= q 0) (>= r 0) (< r (abs b)) (= (abs a) (+ (* q (abs b)) r))))
; Magnitude bound.
(push)(assert (> q (abs a)))(check-sat)(pop)
; The only unrepresentable quotient is MIN / -1.
(push)(assert (not (and (= a (- 2147483648)) (= b (- 1)))))(assert (not (fits quotient)))(check-sat)(pop)
; Remainder fits and has dividend sign (or zero).
(push)(assert (not (fits remainder)))(check-sat)(pop)
(push)(assert (or (and (< a 0) (> remainder 0)) (and (>= a 0) (< remainder 0))))(check-sat)(pop)
; Exact signed reconstruction.
(push)(assert (distinct a (+ (* quotient b) remainder)))(check-sat)(pop)
; Concrete controls: exceptional quotient, negative remainder, zero remainder.
(push)(assert (= a (- 2147483648)))(assert (= b (- 1)))(assert (not (fits quotient)))(check-sat)(pop)
(push)(assert (= a (- 5)))(assert (= b 2))(assert (= remainder (- 1)))(check-sat)(pop)
(push)(assert (= a (- 2147483648)))(assert (= b (- 1)))(assert (= remainder 0))(check-sat)(pop)
