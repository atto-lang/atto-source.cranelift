; Parametric identity projection: arbitrary nonnegative integer dispatch IDs.
; No ID reuse, atomic operations, one task; no whole-task debt or liveness claim.
(set-logic ALL)
(declare-datatypes ((S 0)) (((mk (p (Array Int Int)) (r (Array Int Int)) (e (Array Int Int)) (live Int) (terminal Bool)))))
(declare-const a S)
(declare-const b S)
(declare-const i Int)
(declare-const j Int)
(declare-const op Int)
; 0 absent, 1 queued, 2 run claim, 3 live, 4 discard claim, 5 released.
(define-fun phase ((s S) (k Int)) Int (select (p s) k))
(define-fun receipt ((s S) (k Int)) Int (select (r s) k))
(define-fun entry ((s S) (k Int)) Int (select (e s) k))
(define-fun point ((s S) (k Int)) Bool
 (and (<= 0 (phase s k)) (<= (phase s k) 5)
      (= (receipt s k) (ite (= (phase s k) 5) 1 0))
      (<= 0 (entry s k)) (<= (entry s k) 1)
      (=> (= (phase s k) 3) (= (entry s k) 1))
      (=> (and (not (= (phase s k) 3)) (not (= (phase s k) 5))) (= (entry s k) 0))
      (= (= (phase s k) 3) (= (live s) k))))
(define-fun upd ((s S) (k Int) (ph Int) (re Int) (en Int) (l Int) (t Bool)) S
 (mk (store (p s) k ph) (store (r s) k re) (store (e s) k en) l t))
(define-fun step ((s S) (t S) (k Int) (o Int)) Bool
 (or
  (and (= o 0) (= (phase s k) 0) (not (terminal s)) (= t (upd s k 1 0 0 (live s) false)))
  (and (= o 1) (= (phase s k) 1) (= t (upd s k 2 0 0 (live s) (terminal s))))
  (and (= o 2) (= (phase s k) 1) (= t (upd s k 4 0 0 (live s) (terminal s))))
  (and (= o 3) (= (phase s k) 2) (not (terminal s)) (= (live s) (- 1)) (= t (upd s k 3 0 1 k false)))
  (and (= o 4) (= (phase s k) 2) (or (terminal s) (>= (live s) 0)) (= t (upd s k 5 1 0 (live s) (terminal s))))
  (and (= o 5) (= (phase s k) 3) (= t (upd s k 5 1 1 (- 1) (terminal s))))
  (and (= o 6) (= (phase s k) 3) (= t (upd s k 5 1 1 (- 1) true)))
  (and (= o 7) (= (phase s k) 4) (= t (upd s k 5 1 0 (live s) true)))
  (and (= o 8) (= t (mk (p s) (r s) (e s) (live s) true)))
  (and (= o 9) (= t s))))
(assert (>= i 0)) (assert (>= j 0))
(define-fun pre () Bool (and (>= (live a) (- 1)) (point a i) (point a j)))
; Inductive base, universal point preservation, global live domain.
(push) (assert (not (point (mk ((as const (Array Int Int)) 0) ((as const (Array Int Int)) 0) ((as const (Array Int Int)) 0) (- 1) false) j))) (check-sat) (pop)
(push) (assert pre) (assert (step a b i op)) (assert (not (point b j))) (check-sat) (pop)
(push) (assert pre) (assert (step a b i op)) (assert (< (live b) (- 1))) (check-sat) (pop)
; Local identity isolation and monotone irreversible receipts/entry.
(push) (assert pre) (assert (step a b i op)) (assert (distinct i j)) (assert (or (distinct (phase a j) (phase b j)) (distinct (receipt a j) (receipt b j)) (distinct (entry a j) (entry b j)))) (check-sat) (pop)
(push) (assert pre) (assert (step a b i op)) (assert (= (phase a j) 5)) (assert (distinct (phase b j) 5)) (check-sat) (pop)
(push) (assert pre) (assert (step a b i op)) (assert (or (< (receipt b j) (receipt a j)) (< (entry b j) (entry a j)))) (check-sat) (pop)
(push) (assert pre) (assert (step a b i op)) (assert (terminal a)) (assert (or (not (terminal b)) (> (entry b j) (entry a j)) (and (= (phase a j) 0) (distinct (phase b j) 0)))) (check-sat) (pop)
(push) (assert pre) (assert (step a b i op)) (assert (distinct i j)) (assert (= (phase b i) 3)) (assert (= (phase b j) 3)) (check-sat) (pop)
; Existing live identity cannot be evicted by another ID.
(push) (assert pre) (assert (step a b i op)) (assert (distinct i j)) (assert (= (phase a j) 3)) (assert (distinct (live b) j)) (check-sat) (pop)
; Positive witnesses: dynamic admission, real entry, discard while sibling live.
(push) (assert pre) (assert (step a b i 0)) (check-sat) (pop)
(push) (assert pre) (assert (step a b i 3)) (check-sat) (pop)
(push) (assert pre) (assert (distinct i j)) (assert (= (phase a j) 3)) (assert (step a b i 7)) (check-sat) (pop)
; Negative controls: repeat receipt, terminal entry, foreign live eviction, reuse released ID.
(push) (assert pre) (assert (= (phase a i) 5)) (assert (not (point (upd a i 5 2 (entry a i) (live a) (terminal a)) i))) (check-sat) (pop)
(push) (assert pre) (assert (terminal a)) (assert (= (phase a i) 2)) (assert (= (live a) (- 1))) (assert (> (entry (upd a i 3 0 1 i true) i) (entry a i))) (check-sat) (pop)
(push) (assert pre) (assert (distinct i j)) (assert (= (phase a j) 3)) (assert (= (phase a i) 2)) (assert (not (point (upd a i 3 0 1 i (terminal a)) j))) (check-sat) (pop)
(push) (assert pre) (assert (= (phase a i) 5)) (assert (< (receipt (upd a i 1 0 0 (live a) false) i) (receipt a i))) (check-sat) (pop)
