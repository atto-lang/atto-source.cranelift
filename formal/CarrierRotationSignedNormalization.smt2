; MODEL_ONLY: signed remainder normalization, conditional on the remainder contract.
(set-logic QF_LIA)
(declare-const m Int)
(declare-const r Int)
(declare-const rank Int)
(assert (and (<= 1 m) (<= m 511) (< (- m) r) (< r m) (<= 0 rank) (< rank m)))
(define-fun shift () Int (ite (< r 0) (+ r m) r))
(define-fun x () Int (+ r rank))
(define-fun direct () Int (ite (< x 0) (+ x m) (ite (>= x m) (- x m) x)))
(define-fun y () Int (+ shift rank))
(define-fun normalized () Int (ite (>= y m) (- y m) y))
; Normalized remainder and both implementations are within range.
(push)(assert (or (< shift 0) (>= shift m)))(check-sat)(pop)
(push)(assert (or (< direct 0) (>= direct m)))(check-sat)(pop)
(push)(assert (or (< normalized 0) (>= normalized m)))(check-sat)(pop)
; Normalizing before rank addition equals normalizing after rank addition.
(push)(assert (distinct direct normalized))(check-sat)(pop)
; Intermediate arithmetic is bounded, so no machine overflow in these expressions.
(push)(assert (or (< x (- 510)) (> x 1020) (< y 0) (> y 1020)))(check-sat)(pop)
; Negative remainder, upper wrap, and singleton witnesses.
(push)(assert (< x 0))(assert (= direct (+ x m)))(check-sat)(pop)
(push)(assert (>= y m))(check-sat)(pop)
(push)(assert (= m 1))(assert (= direct 0))(check-sat)(pop)
; Mutation witnesses: omitted negative normalization and wrong wrap boundary.
(push)(assert (< r 0))(assert (= rank 0))(assert (distinct r normalized))(check-sat)(pop)
(push)(assert (= y m))(assert (distinct (ite (> y m) (- y m) y) normalized))(check-sat)(pop)
