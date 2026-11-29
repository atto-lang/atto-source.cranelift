; Pure OR tree composition under a single common signed interval.
(set-logic QF_BV)
(declare-const x (_ BitVec 64))
(declare-const lo (_ BitVec 64))
(declare-const hi (_ BitVec 64))
(declare-const a (_ BitVec 128))
(declare-const b (_ BitVec 128))
(declare-const label (_ BitVec 64))
(define-fun inside ((v (_ BitVec 64))) Bool (and (bvsle lo v) (bvsle v hi)))
(define-fun residue ((v (_ BitVec 64))) (_ BitVec 128) ((_ zero_extend 64) (bvand v (_ bv127 64))))
(define-fun bit ((m (_ BitVec 128))) Bool (= (bvand (bvlshr m (residue x)) (_ bv1 128)) (_ bv1 128)))
(define-fun matches ((m (_ BitVec 128))) Bool (and (inside x) (bit m)))
(define-fun singleton () (_ BitVec 128) (bvshl (_ bv1 128) (residue label)))
(assert (bvsle lo hi))
(assert (bvult (bvsub hi lo) (_ bv128 64)))
; Leaf correctness in the common interval.
(push) (assert (inside label)) (assert (distinct (= x label) (matches singleton))) (check-sat) (pop)
; Internal node corresponds to Choose(left,1,right), for boolean leaves.
(push) (assert (distinct (ite (matches a) true (matches b)) (matches (bvor a b)))) (check-sat) (pop)
; Empty mask is false.
(push) (assert (matches (_ bv0 128))) (check-sat) (pop)
; Repeated identical leaves are idempotent (not source admission).
(push) (assert (distinct (matches a) (matches (bvor a a)))) (check-sat) (pop)
; Fault witnesses: intersection instead of union, missing range, nonboolean true arm.
(push) (assert (distinct (matches (bvor a b)) (matches (bvand a b)))) (check-sat) (pop)
(push) (assert (not (inside x))) (assert (bit a)) (check-sat) (pop)
(push) (assert (matches a)) (assert (distinct (ite (matches a) (_ bv2 64) (_ bv0 64)) (ite (matches a) (_ bv1 64) (_ bv0 64)))) (check-sat) (pop)
