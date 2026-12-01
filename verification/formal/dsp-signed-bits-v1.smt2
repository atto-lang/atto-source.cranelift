; Signed machine-width bridge for canonical DSP average.
; Uses the separately proved mathematical product and quotient bounds.
; Not a proof of backend instruction selection or multiplication refinement.
(set-logic QF_BV)
(declare-const sum (_ BitVec 64))
(declare-const quotient (_ BitVec 64))
(declare-const product (_ BitVec 64))
(define-fun zero () (_ BitVec 64) (_ bv0 64))
(define-fun magnitude () (_ BitVec 64) (ite (bvslt sum zero) (bvneg sum) sum))
(define-fun result () (_ BitVec 64) (ite (bvslt sum zero) (bvneg quotient) quotient))
(assert (and (bvsge sum (_ bv18446744071562067968 64)) (bvsle sum (_ bv2147418112 64))))
(assert (bvule quotient (_ bv32768 64)))
(assert (bvule product (_ bv4294901760 64)))
; Absolute value cannot overflow or leave the proven magnitude domain.
(push)
(assert (or (bvslt magnitude zero) (bvugt magnitude (_ bv2147483648 64))))(check-sat)
(pop)
; Signed and unsigned comparisons agree over the established product domain.
(push)
(assert (distinct (bvsle product magnitude) (bvule product magnitude)))(check-sat)
(pop)
; Negative quotient restoration stays within signed sample magnitude.
(push)
(assert (or (bvslt result (_ bv18446744073709518848 64)) (bvsgt result (_ bv32768 64))))(check-sat)
(pop)
; Nonnegative and negative paths preserve magnitude exactly.
(push)
(assert (distinct (ite (bvslt result zero) (bvneg result) result) quotient))(check-sat)
(pop)
; Zero quotient never creates a distinct negative zero.
(push)
(assert (= quotient zero))(assert (distinct result zero))(check-sat)
(pop)
; A valid restored quotient cannot equal the invalid sentinel.
(push)
(assert (= result (_ bv9223372036854775809 64)))(check-sat)
(pop)
; Boundary and negative-zero controls.
(push)
(assert (= sum (_ bv18446744071562067968 64)))(assert (= quotient (_ bv32768 64)))
(assert (= result (_ bv18446744073709518848 64)))(check-sat)
(pop)
(push)
(assert (= sum (_ bv18446744073709551615 64)))(assert (= quotient zero))(assert (= result zero))(check-sat)
(pop)
