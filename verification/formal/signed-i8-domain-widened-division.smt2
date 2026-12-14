; Bounded signed 8-bit input domain, with widened 16-bit arithmetic.
; Models integer semantics, not native machine-code refinement.
(set-logic QF_BV)
(set-option :timeout 10000)
(declare-const a (_ BitVec 8))
(declare-const b (_ BitVec 8))
(define-fun x () (_ BitVec 16) ((_ sign_extend 8) a))
(define-fun y () (_ BitVec 16) ((_ sign_extend 8) b))
(define-fun neg ((n (_ BitVec 16))) Bool (bvslt n #x0000))
(define-fun mag ((n (_ BitVec 16))) (_ BitVec 16) (ite (neg n) (bvneg n) n))
(define-fun q () (_ BitVec 16) (bvsdiv x y))
(define-fun r () (_ BitVec 16) (bvsrem x y))
(define-fun uq () (_ BitVec 16) (bvudiv (mag x) (mag y)))
(define-fun sq () (_ BitVec 16) (ite (distinct (neg x) (neg y)) (bvneg uq) uq))
(define-fun valid () Bool (distinct y #x0000))
; Signed quotient equals sign-restored unsigned magnitude division.
(push) (assert valid) (assert (distinct q sq)) (check-sat) (pop)
; Division never overflows widened 16-bit result for admitted 8-bit operands.
(push) (assert valid) (assert (or (bvslt q #xff80) (bvsgt q #x0080))) (check-sat) (pop)
; Widened quotient and remainder decompose the dividend exactly.
(push) (assert valid) (assert (distinct x (bvadd (bvmul q y) r))) (check-sat) (pop)
; Remainder is strictly smaller in magnitude than the divisor.
(push) (assert valid) (assert (bvuge (mag r) (mag y))) (check-sat) (pop)
; Nonzero remainder has dividend sign.
(push) (assert valid) (assert (distinct r #x0000)) (assert (distinct (neg r) (neg x))) (check-sat) (pop)
; The narrowed quotient differs on MIN/-1: must not narrow to input width.
(push) (assert (= a #x80)) (assert (= b #xff)) (assert (distinct q ((_ sign_extend 8) ((_ extract 7 0) q)))) (check-sat) (pop)
; Unsigned and floor interpretations disagree with truncation for -7 / 3.
(push) (assert (= a #xf9)) (assert (= b #x03)) (assert (distinct q (bvudiv x y))) (check-sat) (pop)
(push) (assert (= a #xf9)) (assert (= b #x03)) (assert (distinct q #xfffd)) (check-sat) (pop)
