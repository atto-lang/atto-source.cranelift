; Abstract signed 64-bit comparison normalization, applicable to any backend.
; Sign-bit bias maps signed ordering to unsigned ordering without changing equality.
; This proves algebra only, not that any particular compiler uses this transformation.
(set-logic QF_BV)
(declare-const x (_ BitVec 64))
(declare-const y (_ BitVec 64))
(declare-const lo (_ BitVec 64))
(declare-const hi (_ BitVec 64))
(define-fun bias ((v (_ BitVec 64))) (_ BitVec 64) (bvxor v #x8000000000000000))
; Equality and all four signed order relations.
(push) (assert (distinct (= x y) (= (bias x) (bias y)))) (check-sat) (pop)
(push) (assert (distinct (bvslt x y) (bvult (bias x) (bias y)))) (check-sat) (pop)
(push) (assert (distinct (bvsle x y) (bvule (bias x) (bias y)))) (check-sat) (pop)
(push) (assert (distinct (bvsgt x y) (bvugt (bias x) (bias y)))) (check-sat) (pop)
(push) (assert (distinct (bvsge x y) (bvuge (bias x) (bias y)))) (check-sat) (pop)
; Closed interval membership, including inverted intervals.
(push) (assert (distinct (and (bvsle lo x) (bvsle x hi)) (and (bvule (bias lo) (bias x)) (bvule (bias x) (bias hi))))) (check-sat) (pop)
; Bias is bijective (self inverse), including both signed endpoints.
(push) (assert (distinct (bias (bias x)) x)) (check-sat) (pop)
(push) (assert (or (distinct (bias #x8000000000000000) #x0000000000000000) (distinct (bias #x7fffffffffffffff) #xffffffffffffffff))) (check-sat) (pop)
; SAT controls: unsigned ordering without bias disagrees across sign boundary.
(push) (assert (bvslt x y)) (assert (not (bvult x y))) (check-sat) (pop)
(push) (assert (bvult x y)) (assert (not (bvslt x y))) (check-sat) (pop)
; Dropping either endpoint condition admits a value outside a valid interval.
(push) (assert (bvsle lo hi)) (assert (bvsle x hi)) (assert (bvslt x lo)) (check-sat) (pop)
(push) (assert (bvsle lo hi)) (assert (bvsle lo x)) (assert (bvsgt x hi)) (check-sat) (pop)
