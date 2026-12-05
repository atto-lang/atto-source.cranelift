; Checked multiplication reassociation: exact intermediate arithmetic, not a compiler proof.
(set-logic QF_NIA)
(set-option :timeout 10000)
(define-fun lo () Int (- 9223372036854775808))
(define-fun hi () Int 9223372036854775807)
(define-fun fits ((x Int)) Bool (and (<= lo x) (<= x hi)))
(declare-const a Int)
(declare-const b Int)
(declare-const c Int)
(assert (and (fits a) (fits b) (fits c)))
(define-fun p () Int (* a b))
(define-fun q () Int (* b c))
(define-fun t () Int (* a b c))
(define-fun ls () Int (ite (not (fits p)) 1 (ite (not (fits t)) 2 0)))
(define-fun rs () Int (ite (not (fits q)) 1 (ite (not (fits t)) 2 0)))
; Algebraic equality and exact guard for matching failure ordinal.
(push)(assert (distinct (* p c) (* a q)))(check-sat)(pop)
(push)(assert (xor (= ls rs) (= (fits p) (fits q))))(check-sat)(pop)
; Zero annihilation does not permit erasing the earlier checked product.
(push)(assert (= c 0))(assert (distinct rs 0))(check-sat)(pop)
(push)(assert (= c 0))(assert (xor (= ls 0) (fits p)))(check-sat)(pop)
; Both successful results are representable.
(push)(assert (= ls 0))(assert (= rs 0))(assert (not (fits t)))(check-sat)(pop)
; Explicit nonvacuity and incorrect-rewrite witnesses.
(push)(assert (= a 2))(assert (= b 3))(assert (= c 7))(assert (= ls 0))(assert (= rs 0))(check-sat)(pop)
(push)(assert (= a hi))(assert (= b 2))(assert (= c 0))(assert (= ls 1))(assert (= rs 0))(check-sat)(pop)
(push)(assert (= a 0))(assert (= b hi))(assert (= c 2))(assert (= ls 0))(assert (= rs 1))(check-sat)(pop)
(push)(assert (= a lo))(assert (= b (- 1)))(assert (= c (- 1)))(assert (= ls 1))(assert (= rs 0))(check-sat)(pop)
(push)(assert (= a hi))(assert (= b 1))(assert (= c 2))(assert (= ls 2))(assert (= rs 2))(check-sat)(pop)
