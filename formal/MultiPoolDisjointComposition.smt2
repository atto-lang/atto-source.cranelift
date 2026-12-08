; Pointwise lemma for two disjoint atomic pool transactions.
; Other selected pools and nonempty-set admission are represented by oa/ob.
; Lift pointwise to all pools only when selected sets are disjoint globally,
; capacity is immutable and transactions are serialized at linearization.
(set-logic QF_LIA)
(declare-const cap Int)
(declare-const used Int)
(declare-const a Int)
(declare-const b Int)
(declare-const sa Bool)
(declare-const sb Bool)
(declare-const ra Bool)
(declare-const rb Bool)
(declare-const oa Bool)
(declare-const ob Bool)
(define-fun valid ((u Int)) Bool (and (<= 0 u) (<= u cap)))
(define-fun guard ((u Int) (s Bool) (r Bool) (q Int)) Bool
  (or (not s) (and (<= 0 q) (ite r (<= q (- cap u)) (<= q u)))))
(define-fun admit-a ((u Int)) Bool (and oa (guard u sa ra a)))
(define-fun admit-b ((u Int)) Bool (and ob (guard u sb rb b)))
(define-fun step ((u Int) (s Bool) (r Bool) (q Int) (ok Bool)) Int
  (ite (and s ok) (ite r (+ u q) (- u q)) u))
(define-fun A ((u Int)) Int (step u sa ra a (admit-a u)))
(define-fun B ((u Int)) Int (step u sb rb b (admit-b u)))
(assert (and (<= 0 cap) (<= cap 18446744073709551615) (valid used)))
; Prove admission stability, commutation, bounds, and denied-operation stutter.
(push)
(assert (not (and sa sb)))
(push)(assert (distinct (admit-a used) (admit-a (B used))))(check-sat)(pop)
(push)(assert (distinct (admit-b used) (admit-b (A used))))(check-sat)(pop)
(push)(assert (distinct (A (B used)) (B (A used))))(check-sat)(pop)
(push)(assert (or (not (valid (A (B used)))) (not (valid (B (A used))))))(check-sat)(pop)
(push)(assert (not (admit-a used)))(assert (distinct (B (A used)) (B used)))(check-sat)(pop)
(push)(assert (not (admit-b used)))(assert (distinct (A (B used)) (A used)))(check-sat)(pop)
; Nonvacuity: selected A admitted, unselected B admitted.
(push)(assert sa)(assert (not sb))(assert ra)(assert oa)(assert ob)(assert (= cap 10))(assert (= used 2))(assert (= a 3))(assert (admit-a used))(assert (admit-b used))(assert (= (A (B used)) 5))(check-sat)(pop)
; Nonvacuity: selected A denied, B admitted.
(push)(assert sa)(assert (not sb))(assert ra)(assert oa)(assert ob)(assert (= cap 10))(assert (= used 9))(assert (= a 3))(assert (not (admit-a used)))(assert (admit-b used))(check-sat)(pop)
(pop)
; Negative control: overlapping transactions need not commute.
(push)(assert sa)(assert sb)(assert ra)(assert rb)(assert oa)(assert ob)(assert (= cap 10))(assert (= used 0))(assert (= a 7))(assert (= b 6))(assert (distinct (A (B used)) (B (A used))))(check-sat)(pop)
; Negative control: allowing an unselected operation to update breaks framing.
(push)(assert (not sa))(assert oa)(assert ra)(assert (= cap 10))(assert (= used 0))(assert (= a 1))(assert (distinct (step used true ra a (admit-a used)) used))(check-sat)(pop)
