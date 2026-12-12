; Abstract pointwise copy-loop induction for the bounded i64 growable Array.
; Integer cell positions, 64-bit payloads. Not compiler/machine-code refinement.
(set-logic ALL)
(declare-const cap Int)
(declare-const j Int)
(declare-const i Int)
(declare-const initial (Array Int (_ BitVec 64)))
(declare-const mem (Array Int (_ BitVec 64)))
(declare-const value (_ BitVec 64))
(define-fun zero () (_ BitVec 64) #x0000000000000000)
(define-fun old () Int (- cap 1))
(define-fun new () Int (- (* 2 cap) 1))
(define-fun end () Int (+ new (* 2 cap)))
(define-fun domain () Bool (or (= cap 1) (= cap 2) (= cap 4) (= cap 8)))
(define-fun inv ((k Int) (a (Array Int (_ BitVec 64))) (p Int)) Bool
 (ite (and (<= old p) (< p (+ old cap)))
      (= (select a p) (ite (< (- p old) k) zero (select initial p)))
      (ite (and (<= new p) (< p (+ new cap)))
           (= (select a p) (ite (< (- p new) k) (select initial (+ old (- p new))) (select initial p)))
           (= (select a p) (select initial p)))))
(define-fun step () (Array Int (_ BitVec 64))
 (store (store mem (+ new j) (select mem (+ old j))) (+ old j) zero))
(define-fun appended () (Array Int (_ BitVec 64)) (store mem (+ new cap) value))
(assert domain)
; Initialization establishes pointwise invariant for every cell.
(push) (assert (not (inv 0 initial i))) (check-sat) (pop)
; Step proof uses the arbitrary observer and read source invariant.
(push) (assert (and (<= 0 j) (< j cap)))
 (assert (inv j mem i)) (assert (inv j mem (+ old j)))
 (assert (not (inv (+ j 1) step i))) (check-sat) (pop)
; Ranking function decreases strictly and remains nonnegative.
(push) (assert (and (<= 0 j) (< j cap)))
 (assert (or (< (- cap (+ j 1)) 0) (>= (- cap (+ j 1)) (- cap j)))) (check-sat) (pop)
; A completed copy preserves all live payloads and clears old live cells.
(push) (assert (and (<= 0 i) (< i cap)))
 (assert (inv cap mem (+ new i))) (assert (inv cap mem (+ old i)))
 (assert (or (distinct (select mem (+ new i)) (select initial (+ old i)))
             (distinct (select mem (+ old i)) zero))) (check-sat) (pop)
; The append slot does not alias any preserved element or old live cell.
(push) (assert (and (<= 0 i) (< i cap)))
 (assert (or (= (+ new cap) (+ new i)) (= (+ new cap) (+ old i))
             (>= (+ new cap) end) (>= (+ new cap) 31))) (check-sat) (pop)
; Append preserves every copied element.
(push) (assert (and (<= 0 i) (< i cap))) (assert (inv cap mem (+ new i)))
 (assert (distinct (select appended (+ new i)) (select initial (+ old i)))) (check-sat) (pop)
; Append publishes exactly the new value.
(push) (assert (distinct (select appended (+ new cap)) value)) (check-sat) (pop)
; Nonvacuity: final copy step at maximum permitted growth, nonzero payload.
(push) (assert (= cap 8)) (assert (= j 7))
 (assert (inv j mem (+ old j))) (assert (distinct (select initial (+ old j)) zero))
 (assert (= (select step (+ new j)) (select initial (+ old j)))) (check-sat) (pop)
; Mutant: omit destination store.
(push) (assert (= j 0)) (assert (inv j mem (+ old j))) (assert (inv j mem (+ new j)))
 (assert (distinct (select initial (+ old j)) (select initial (+ new j))))
 (assert (not (inv (+ j 1) (store mem (+ old j) zero) (+ new j)))) (check-sat) (pop)
; Mutant: omit clearing source.
(push) (assert (= j 0)) (assert (inv j mem (+ old j)))
 (assert (distinct (select initial (+ old j)) zero))
 (assert (not (inv (+ j 1) (store mem (+ new j) (select mem (+ old j))) (+ old j)))) (check-sat) (pop)
; Mutant: zero before reading source.
(push) (assert (= j 0)) (assert (inv j mem (+ old j)))
 (assert (distinct (select initial (+ old j)) zero))
 (assert (not (inv (+ j 1) (store (store mem (+ old j) zero) (+ new j) zero) (+ new j)))) (check-sat) (pop)
; Mutant: append at the previous live index, clobbering a copied element.
(push) (assert (= i (- cap 1))) (assert (inv cap mem (+ new i)))
 (assert (distinct value (select initial (+ old i))))
 (assert (distinct (select (store mem (+ new i) value) (+ new i)) (select initial (+ old i)))) (check-sat) (pop)
