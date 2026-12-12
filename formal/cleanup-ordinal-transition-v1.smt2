; Abstract cleanup ordinal transitions, not guest destruction or compiler refinement.
(set-logic QF_BV)
(declare-const cap (_ BitVec 64))
(declare-const count (_ BitVec 64))
(define-fun one () (_ BitVec 64) (_ bv1 64))
(define-fun p ((n (_ BitVec 64))) (_ BitVec 64)
  (bvsub (bvshl one n) one))
(define-fun bounded () Bool (and (bvule count cap) (bvule cap (_ bv64 64))))
(define-fun can-init () Bool (and bounded (bvult count cap)))
(define-fun can-drop () Bool (and bounded (bvugt count (_ bv0 64))))
(define-fun after-init () (_ BitVec 64) (bvor (p count) (bvshl one count)))
(define-fun after-drop () (_ BitVec 64) (bvand (p count) (bvnot (bvshl one (bvsub count one)))))
; Initializing next ordinal extends exactly the valid prefix.
(push) (assert can-init) (assert (distinct after-init (p (bvadd count one)))) (check-sat) (pop)
; Dropping reverse lexical ordinal removes exactly the highest initialized bit.
(push) (assert can-drop) (assert (distinct after-drop (p (bvsub count one)))) (check-sat) (pop)
; Both transitions stay within bounds and strictly change the mask.
(push) (assert can-init) (assert (or (bvugt (bvadd count one) cap) (= after-init (p count)))) (check-sat) (pop)
(push) (assert can-drop) (assert (or (bvuge (bvsub count one) count) (= after-drop (p count)))) (check-sat) (pop)
; Inverse operations recover the prefix, including capacity 64.
(push) (assert can-init) (assert (distinct (bvand after-init (bvnot (bvshl one count))) (p count))) (check-sat) (pop)
(push) (assert can-drop) (assert (distinct (bvor after-drop (bvshl one (bvsub count one))) (p count))) (check-sat) (pop)
; SAT nonvacuity: full-width last initialization, full-width first drop.
(push) (assert can-init) (assert (= cap (_ bv64 64))) (assert (= count (_ bv63 64))) (check-sat) (pop)
(push) (assert can-drop) (assert (= count (_ bv64 64))) (check-sat) (pop)
; SAT mutants: dropping bit zero instead of highest; init at count+1 instead of count.
(push) (assert can-drop) (assert (distinct (bvand (p count) (bvnot one)) (p (bvsub count one)))) (check-sat) (pop)
(push) (assert can-init) (assert (distinct (bvor (p count) (bvshl one (bvadd count one))) (p (bvadd count one)))) (check-sat) (pop)
