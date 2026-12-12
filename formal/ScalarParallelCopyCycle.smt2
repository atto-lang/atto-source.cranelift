; Single cycle parallel copy: destination j receives original successor j+1,
; final destination receives original slot 0. One separate scalar temporary.
; A cycle is already enumerated in its dependency order. No graph decomposition,
; fanout scheduling, allocation, compiler refinement or machine memory model.
(set-logic QF_AUFLIA)
(declare-const n Int)
(declare-const k Int)
(declare-const j Int)
(declare-const snapshot (Array Int Int))
(declare-const live (Array Int Int))
(declare-const temp Int)
(define-fun valid ((i Int)) Bool (and (<= 0 i) (< i n)))
(define-fun successor ((i Int)) Int (ite (= i (- n 1)) 0 (+ i 1)))
(define-fun expected ((i Int)) Int (select snapshot (successor i)))
(define-fun point ((i Int) (p Int) (a (Array Int Int))) Bool
  (= (select a i) (ite (and (valid i) (< i p)) (expected i) (select snapshot i))))
(assert (>= n 1))
; 1: initial state matches every point, including external cells.
(push)(assert (not (point j 0 snapshot)))(check-sat)(pop)
(assert (and (<= 0 k n) (= temp (select snapshot 0))))
(assert (point j k live))
(assert (point k k live))
(assert (point (+ k 1) k live))
(assert (point 0 k live))
(define-fun enabled () Bool (< k n))
(define-fun operand () Int (ite (= k (- n 1)) temp (select live (+ k 1))))
(define-fun after () (Array Int Int) (ite enabled (store live k operand) live))
(define-fun k2 () Int (+ k (ite enabled 1 0)))
; 2-4: progress, valid read/write indices, local source value.
(push)(assert (or (< k2 k) (> k2 n) (and enabled (= k2 k))))(check-sat)(pop)
(push)(assert enabled)(assert (or (not (valid k)) (and (distinct k (- n 1)) (not (valid (+ k 1))))))(check-sat)(pop)
(push)(assert enabled)(assert (distinct operand (expected k)))(check-sat)(pop)
; 5-9: pointwise induction, noninterference, completion, stutter, final wrap.
(push)(assert (not (point j k2 after)))(check-sat)(pop)
(push)(assert (distinct j k))(assert (distinct (select after j) (select live j)))(check-sat)(pop)
(push)(assert (= k2 n))(assert (valid j))(assert (distinct (select after j) (expected j)))(check-sat)(pop)
(push)(assert (not enabled))(assert (or (distinct after live) (distinct k2 k)))(check-sat)(pop)
(push)(assert enabled)(assert (= k (- n 1)))(assert (distinct (select after k) temp))(check-sat)(pop)
; 10: no external storage writes (temporary is separate).
(push)(assert (not (valid j)))(assert (distinct (select after j) (select snapshot j)))(check-sat)(pop)
; 11-14: nonvacuity for identity, interior step, final overwrite hazard, completed stutter.
(push)(assert (and (= n 1) (= k 0) enabled (= (select after 0) (select snapshot 0))))(check-sat)(pop)
(push)(assert (and (> n 2) (= k 1) enabled (distinct (select live k) operand)))(check-sat)(pop)
(push)(assert (and (> n 1) (= k (- n 1)) enabled (distinct (select live 0) temp)))(check-sat)(pop)
(push)(assert (= k n))(assert (= after live))(check-sat)(pop)
