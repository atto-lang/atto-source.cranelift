; Logical lease identity across two distinct task owners, not authentication.
(set-logic QF_LIA)
(declare-const owner Int)
(declare-const other Int)
(declare-const g Int)
(declare-const t Int)
(declare-const s Int)
(assert (and (> owner 0) (> other 0) (not (= owner other)) (> g 0) (> t 0) (>= s 0)))
(define-fun matches ((o Int) (og Int) (ot Int) (os Int)) Bool
  (and (= o owner) (= og g) (= ot t) (= os s)))
(push) (assert (matches other g t s)) (check-sat) (pop)
(push) (assert (matches owner g (+ t 1) s)) (check-sat) (pop)
(push) (assert (matches owner (+ g 1) t s)) (check-sat) (pop)
(push) (assert (matches owner g t (+ s 1))) (check-sat) (pop)
(push) (assert (matches owner g t s)) (check-sat) (pop)
; Missing owner guard accepts a different task's matching local identity.
(push) (assert (not (matches other g t s))) (assert (and (= g g) (= t t) (= s s))) (check-sat) (pop)
