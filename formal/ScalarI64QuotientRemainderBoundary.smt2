; Signed i64 quotient/remainder boundary lemma, not implementation refinement.
; q and r are abstract magnitudes of truncating division; assume necessary bounds.
(set-logic QF_LIA)
(define-fun lo () Int (- 9223372036854775808))
(define-fun hi () Int 9223372036854775807)
(define-fun fits ((v Int)) Bool (and (<= lo v) (<= v hi)))
(declare-const a Int)
(declare-const b Int)
(declare-const q Int)
(declare-const r Int)
(define-fun aa () Int (ite (< a 0) (- a) a))
(define-fun bb () Int (ite (< b 0) (- b) b))
(assert (and (fits a) (fits b) (<= 0 q) (<= q aa) (<= 0 r) (<= r aa)))
(assert (=> (distinct b 0) (< r bb)))
(assert (=> (= bb 1) (and (= q aa) (= r 0))))
(assert (=> (>= bb 2) (<= (* 2 q) aa)))
(define-fun quot () Int (ite (xor (< a 0) (< b 0)) (- q) q))
(define-fun rem () Int (ite (< a 0) (- r) r))
(define-fun exceptional () Bool (and (= a lo) (= b (- 1))))
; The only nonzero-divisor quotient overflow is MIN / -1.
(push)(assert (distinct b 0))(assert (xor (not (fits quot)) exceptional))(check-sat)(pop)
; Remainder is representable even for the exceptional quotient.
(push)(assert (distinct b 0))(assert (not (fits rem)))(check-sat)(pop)
(push)(assert exceptional)(assert (distinct rem 0))(check-sat)(pop)
; Quotient and remainder retain their respective signs.
(push)(assert (distinct b 0))(assert (or (and (< a 0) (> rem 0)) (and (>= a 0) (< rem 0)) (and (xor (< a 0) (< b 0)) (> quot 0)) (and (not (xor (< a 0) (< b 0))) (< quot 0))))(check-sat)(pop)
; Abstract checked classification: zero divisor takes priority, remainder does not share quotient overflow.
(declare-const remainder Bool)
(define-fun status () Int (ite (= b 0) 1 (ite (and (not remainder) exceptional) 2 0)))
(push)(assert (= b 0))(assert (distinct status 1))(check-sat)(pop)
(push)(assert remainder)(assert (distinct b 0))(assert (distinct status 0))(check-sat)(pop)
; Nonvacuity and defective policy witnesses.
(push)(assert exceptional)(assert (not remainder))(assert (= status 2))(check-sat)(pop)
(push)(assert exceptional)(assert remainder)(assert (= status 0))(check-sat)(pop)
(push)(assert (= a lo))(assert (= b 1))(assert (= quot lo))(assert (fits quot))(check-sat)(pop)
(push)(assert (= b 0))(assert (= status 1))(check-sat)(pop)
; Wrongly reuse quotient overflow guard for remainder.
(push)(assert remainder)(assert exceptional)(assert (distinct status 2))(check-sat)(pop)
; Wrongly reject MIN divided by +1.
(push)(assert (= a lo))(assert (= b 1))(assert (not remainder))(assert (= status 0))(check-sat)(pop)
