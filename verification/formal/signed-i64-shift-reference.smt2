; Abstract full-width shift reference, not compiler refinement.
(set-logic QF_BV)
(set-option :timeout 5000)
(declare-const x (_ BitVec 64))
(declare-const n (_ BitVec 64))
(define-fun valid () Bool (and (bvsge n (_ bv0 64)) (bvslt n (_ bv64 64))))
(define-fun L () (_ BitVec 64) (bvshl x n))
(define-fun U () (_ BitVec 64) (bvlshr x n))
(define-fun S () (_ BitVec 64) (bvashr x n))
; Signed range guard is exactly the unsigned low-six-bit domain.
(push) (assert (distinct valid (= ((_ extract 63 6) n) (_ bv0 58)))) (check-sat) (pop)
; Left shift agrees with multiplication by a power of two modulo 2^64.
(push) (assert valid) (assert (distinct L (bvmul x (bvshl (_ bv1 64) n)))) (check-sat) (pop)
; Logical shift agrees with widened zero-extended shift.
(push) (assert valid) (assert (distinct U ((_ extract 63 0) (bvlshr ((_ zero_extend 64) x) ((_ zero_extend 64) n))))) (check-sat) (pop)
; Arithmetic shift agrees with widened signed shift.
(push) (assert valid) (assert (distinct S ((_ extract 63 0) (bvashr ((_ sign_extend 64) x) ((_ zero_extend 64) n))))) (check-sat) (pop)
; Arithmetic right shift is logical shift with sign restoration.
(push) (assert valid) (assert (distinct S (ite (bvslt x (_ bv0 64)) (bvnot (bvlshr (bvnot x) n)) U))) (check-sat) (pop)
; Zero distance leaves all bits unchanged.
(push) (assert (= n (_ bv0 64))) (assert (or (distinct L x) (distinct U x) (distinct S x))) (check-sat) (pop)
; Controls: confuse logical/arithmetic, omit range guard by masking,
; or reverse the direction of a left shift.
(push) (assert valid) (assert (distinct U S)) (check-sat) (pop)
(push) (assert (not valid)) (assert (bvult (bvand n (_ bv63 64)) (_ bv64 64))) (check-sat) (pop)
(push) (assert valid) (assert (distinct L U)) (check-sat) (pop)
