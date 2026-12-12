; Checked i64 distributivity and elimination: pure operands only.
; The arithmetic identity is nonlinear; guard equivalence uses exact
; intermediate results and does not claim production compiler refinement.
(set-logic QF_NIA)
(set-option :timeout 10000)
(define-fun lo () Int (- 9223372036854775808))
(define-fun hi () Int 9223372036854775807)
(define-fun fits ((x Int)) Bool (and (<= lo x) (<= x hi)))
(declare-const a Int)
(declare-const b Int)
(declare-const c Int)
(assert (and (fits a) (fits b) (fits c)))
(define-fun s () Int (+ b c))
(define-fun p () Int (* a b))
(define-fun q () Int (* a c))
(define-fun t () Int (* a s))
(define-fun factored-ok () Bool (and (fits s) (fits t)))
(define-fun expanded-ok () Bool (and (fits p) (fits q) (fits t)))
; The exact unbounded values agree.
(push)(assert (distinct t (+ p q)))(check-sat)(pop)
; All relevant intermediates fitting suffices for both evaluations to return.
(push)(assert (and (fits s) (fits p) (fits q)))(assert (xor factored-ok expanded-ok))(check-sat)(pop)
; Exact guard for equality of observable return/overflow status.
(push)(assert (xor (= factored-ok expanded-ok) (or (not (fits t)) (= (fits s) (and (fits p) (fits q))))))(check-sat)(pop)
; Eager unused computation can be eliminated iff it cannot trap.
; Pure, terminating arithmetic, no side effects or resource observations.
(declare-const unused Int)
(define-fun original-ok () Bool (fits unused))
(push)(assert (xor (= original-ok true) (fits unused)))(check-sat)(pop)
; Nonvacuity and witnesses: factoring and expansion can each erase a trap.
(push)(assert (= a 2))(assert (= b 3))(assert (= c 4))(assert factored-ok)(assert expanded-ok)(check-sat)(pop)
(push)(assert (= a 0))(assert (= b hi))(assert (= c 1))(assert (not factored-ok))(assert expanded-ok)(check-sat)(pop)
(push)(assert (= a hi))(assert (= b 2))(assert (= c (- 2)))(assert factored-ok)(assert (not expanded-ok))(check-sat)(pop)
(push)(assert (= a hi))(assert (= b 1))(assert (= c 1))(assert (not factored-ok))(assert (not expanded-ok))(check-sat)(pop)
(push)(assert (= unused (+ hi 1)))(assert (not original-ok))(check-sat)(pop)
