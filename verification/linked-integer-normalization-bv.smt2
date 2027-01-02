; Conditional bit-vector refinement of the Cranelift normalization select.
; Models wrapping iadd/isub, signed compares, and the exceptional guards.
; Assumes remainder magnitude is valid; does not model native srem or emission.
(set-logic QF_BV)
(set-option :timeout 10000)
(declare-const n (_ BitVec 64))
(declare-const d (_ BitVec 64))
(declare-const r (_ BitVec 64))
(define-fun z () (_ BitVec 64) #x0000000000000000)
(define-fun wide-d () (_ BitVec 65) ((_ sign_extend 1) d))
(define-fun wide-r () (_ BitVec 65) ((_ sign_extend 1) r))
(define-fun mag () (_ BitVec 65) (ite (bvsgt d z) wide-d (bvneg wide-d)))
(define-fun expected () (_ BitVec 65) (ite (bvslt r z) (bvadd wide-r mag) wide-r))
(define-fun actual () (_ BitVec 64) (ite (bvslt r z) (ite (bvsgt d z) (bvadd r d) (bvsub r d)) r))
(define-fun exceptional () Bool (and (= n #x8000000000000000) (= d #xffffffffffffffff)))
(define-fun enters-srem () Bool (and (not (= d z)) (not exceptional)))
; No zero divisor or signed overflow pair reaches modeled srem.
(push) (assert (and enters-srem (= d z))) (check-sat) (pop)
(push) (assert (and enters-srem exceptional)) (check-sat) (pop)
; Conditional normalization invariants, including d = i64::MIN.
(assert (not (= d z)))
(assert (and (bvsgt wide-r (bvneg mag)) (bvslt wide-r mag)))
(push) (assert (not (= ((_ sign_extend 1) actual) expected))) (check-sat) (pop)
(push) (assert (bvslt actual z)) (check-sat) (pop)
(push) (assert (bvsge ((_ sign_extend 1) actual) mag)) (check-sat) (pop)
(push) (assert (and (= d #x8000000000000000) (not (= ((_ sign_extend 1) actual) expected)))) (check-sat) (pop)
; Nonvacuity controls: omit adjustment, choose wrong sign, extreme divisor.
(push) (assert (not (= ((_ sign_extend 1) r) expected))) (check-sat) (pop)
(push) (assert (and (bvslt d z) (bvslt r z) (not (= ((_ sign_extend 1) (bvadd r d)) expected)))) (check-sat) (pop)
(push) (assert (and (= d #x8000000000000000) (= r #xffffffffffffffff) (= actual #x7fffffffffffffff))) (check-sat) (pop)
