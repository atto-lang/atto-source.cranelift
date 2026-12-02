; Abstract signed arithmetic-right-shift by eight (i64).
; Establishes floor quotient, residual, and composition; not compiler lowering.
(set-logic QF_BV)
(declare-const x (_ BitVec 64))
(define-fun q () (_ BitVec 64) (bvashr x #x0000000000000008))
(define-fun r () (_ BitVec 64) (bvand x #x00000000000000ff))
(define-fun wide ((v (_ BitVec 64))) (_ BitVec 72) ((_ sign_extend 8) v))
; Exact widened reconstruction, not modular wraparound.
(push) (assert (distinct (wide x) (bvadd (bvshl (wide q) (_ bv8 72)) (wide r)))) (check-sat) (pop)
; Nonnegative residual less than 256.
(push) (assert (or (bvslt r (_ bv0 64)) (bvsge r (_ bv256 64)))) (check-sat) (pop)
; Floor interval is valid even at signed extrema.
(push) (assert (not (and (bvsle (bvshl (wide q) (_ bv8 72)) (wide x)) (bvslt (wide x) (bvshl (bvadd (wide q) (_ bv1 72)) (_ bv8 72)))))) (check-sat) (pop)
; Quotient is bounded to signed 56 bits.
(push) (assert (or (bvslt q #xff80000000000000) (bvsgt q #x007fffffffffffff))) (check-sat) (pop)
; Logical shift agrees for nonnegative inputs only.
(push) (assert (bvsge x (_ bv0 64))) (assert (distinct q (bvlshr x (_ bv8 64)))) (check-sat) (pop)
; Fixed shift composition.
(push) (assert (distinct (bvashr q (_ bv8 64)) (bvashr x (_ bv16 64)))) (check-sat) (pop)
; For nonnegative operands the quotient agrees with truncating signed division.
(push) (assert (bvsge x (_ bv0 64))) (assert (distinct q (bvsdiv x (_ bv256 64)))) (check-sat) (pop)
; For negative operands with nonzero residual it is exactly truncating quotient minus one.
(push) (assert (bvslt x (_ bv0 64))) (assert (distinct r (_ bv0 64))) (assert (distinct q (bvsub (bvsdiv x (_ bv256 64)) (_ bv1 64)))) (check-sat) (pop)
; Mutation controls: logical shift and truncation do not implement signed floor shift.
(push) (assert (distinct q (bvlshr x (_ bv8 64)))) (check-sat) (pop)
(push) (assert (distinct q (bvsdiv x (_ bv256 64)))) (check-sat) (pop)
; Boundary witnesses.
(push) (assert (= x #x8000000000000000)) (assert (= q #xff80000000000000)) (check-sat) (pop)
(push) (assert (= x #x7fffffffffffffff)) (assert (= q #x007fffffffffffff)) (check-sat) (pop)
