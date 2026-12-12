; Global arbitrary finite selected-set composition (not a runtime refinement).
; Fixed capacities; serialized all-or-nothing transactions; indices outside [0,N) unchanged.
(set-logic ALL)
(set-option :timeout 10000)
(declare-const N Int)
(declare-const cap (Array Int Int))
(declare-const u (Array Int Int))
(declare-const sa (Array Int Bool))
(declare-const sb (Array Int Bool))
(declare-const qa (Array Int Int))
(declare-const qb (Array Int Int))
(declare-const ra Bool)
(declare-const rb Bool)
(define-fun valid ((i Int)) Bool (and (<= 0 i) (< i N)))
(define-fun selected ((s (Array Int Bool)) (i Int)) Bool (and (valid i) (select s i)))
(define-fun admit ((x (Array Int Int)) (s (Array Int Bool)) (q (Array Int Int)) (r Bool)) Bool
 (and (exists ((i Int)) (selected s i))
      (forall ((i Int)) (=> (selected s i) (and (>= (select q i) 0)
        (<= (select q i) (ite r (- (select cap i) (select x i)) (select x i))))))))
(define-fun step ((x (Array Int Int)) (s (Array Int Bool)) (q (Array Int Int)) (r Bool)) (Array Int Int)
 (lambda ((i Int)) (ite (and (selected s i) (admit x s q r))
   (ite r (+ (select x i) (select q i)) (- (select x i) (select q i))) (select x i))))
(define-fun A ((x (Array Int Int))) (Array Int Int) (step x sa qa ra))
(define-fun B ((x (Array Int Int))) (Array Int Int) (step x sb qb rb))
(define-fun inv ((x (Array Int Int))) Bool
 (forall ((i Int)) (=> (valid i) (and (<= 0 (select x i)) (<= (select x i) (select cap i)) (<= (select cap i) 18446744073709551615)))))
(assert (> N 0))
(assert (inv u))
(push)
(assert (forall ((i Int)) (not (and (selected sa i) (selected sb i)))))
; Global admission stability, with other selected pools no longer abstracted away.
(push)(assert (distinct (admit u sa qa ra) (admit (B u) sa qa ra)))(check-sat)(pop)
(push)(assert (distinct (admit u sb qb rb) (admit (A u) sb qb rb)))(check-sat)(pop)
; Extensional ledger equality, including out-of-domain entries.
(push)(assert (distinct (A (B u)) (B (A u))))(check-sat)(pop)
(push)(assert (not (inv (A (B u)))))(check-sat)(pop)
; Full ledger stutter on denial.
(push)(assert (not (admit u sa qa ra)))(assert (distinct (B (A u)) (B u)))(check-sat)(pop)
; A pool outside both sets is framed.
(push)(assert (exists ((i Int)) (and (not (selected sa i)) (not (selected sb i)) (distinct (select (A (B u)) i) (select u i)))))(check-sat)(pop)
; Nonvacuity: two selected disjoint pools, one transaction denied by capacity.
(push)(assert (= N 2))(assert (= cap ((as const (Array Int Int)) 10)))(assert (= u ((as const (Array Int Int)) 8)))(assert (= sa (store ((as const (Array Int Bool)) false) 0 true)))(assert (= sb (store ((as const (Array Int Bool)) false) 1 true)))(assert (= qa ((as const (Array Int Int)) 3)))(assert (= qb ((as const (Array Int Int)) 1)))(assert ra)(assert rb)(assert (not (admit u sa qa ra)))(assert (admit u sb qb rb))(check-sat)(pop)
(pop)
; Negative control: overlapping accepted-in-isolation reserves compete for capacity.
(push)(assert (= N 1))(assert (= cap ((as const (Array Int Int)) 10)))(assert (= u ((as const (Array Int Int)) 0)))(assert (= sa ((as const (Array Int Bool)) true)))(assert (= sb sa))(assert (= qa ((as const (Array Int Int)) 7)))(assert (= qb ((as const (Array Int Int)) 6)))(assert ra)(assert rb)(assert (distinct (select (A (B u)) 0) (select (B (A u)) 0)))(check-sat)(pop)
