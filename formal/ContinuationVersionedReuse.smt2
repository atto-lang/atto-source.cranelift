; Abstract two reusable slots plus fixed aggregate sibling charge.
; Atomic selected operations and coherent snapshots; finite saturating version.
; At version exhaustion no new admissions, but retirement/settlement/close continue.
; No hardware CAS, weak-memory, authentication transport or runtime refinement.
(set-logic QF_LIA)
(declare-const cap Int)
(declare-const rest Int)
(declare-const vmax Int)
(declare-const gmax Int)
(declare-const v Int)
(declare-const closed Bool)
(declare-const a Int)
(declare-const b Int)
(declare-const ga Int)
(declare-const gb Int)
(declare-const op Int)
(declare-const firstA Bool)
(declare-const token Int)
(declare-const retryA Bool)
(define-fun charge ((p Int)) Int (ite (or (= p 1) (= p 2)) 1 0))
(define-fun busy ((x Int) (y Int)) Int (+ rest (charge x) (charge y)))
; 0 idle, 1 live, 2 physically retired/receipt due, 3 exhausted.
(define-fun slot ((p Int) (g Int)) Bool
  (and (<= 0 p 3) (<= 0 g gmax) (=> (= p 0) (< g gmax))
       (=> (or (= p 1) (= p 2)) (> g 0)) (=> (= p 3) (= g gmax))))
(define-fun valid ((x Int) (y Int) (gx Int) (gy Int) (vv Int)) Bool
  (and (slot x gx) (slot y gy) (<= 0 vv vmax) (<= (busy x y) cap)))
(assert (and (> vmax 0) (> gmax 0) (>= cap 0) (>= rest 0) (valid a b ga gb v)))
(define-fun bump ((vv Int)) Int (ite (< vv vmax) (+ vv 1) vv))
(define-fun may-allocate ((x Int) (y Int) (vv Int) (c Bool) (pick Bool)) Bool
  (and (not c) (< vv vmax) (< (busy x y) cap) (= (ite pick x y) 0)))
; First operation: 0 allocate, 1 retire, 2 settle, 3 close.
(define-fun p () Int (ite firstA a b))
(define-fun g () Int (ite firstA ga gb))
(define-fun alloc () Bool (and (= op 0) (may-allocate a b v closed firstA)))
(define-fun retire () Bool (and (= op 1) (= p 1) (= token g)))
(define-fun settle () Bool (and (= op 2) (= p 2) (= token g)))
(define-fun close () Bool (and (= op 3) (not closed)))
(define-fun enabled () Bool (or alloc retire settle close))
(define-fun p2 () Int (ite alloc 1 (ite retire 2 (ite settle (ite (= g gmax) 3 0) p))))
(define-fun g2 () Int (+ g (ite alloc 1 0)))
(define-fun a2 () Int (ite firstA p2 a))
(define-fun b2 () Int (ite firstA b p2))
(define-fun ga2 () Int (ite firstA g2 ga))
(define-fun gb2 () Int (ite firstA gb g2))
(define-fun v2 () Int (ite enabled (bump v) v))
(define-fun closed2 () Bool (or closed close))
; Allocation was prepared against original coherent snapshot. A saturated
; version must not authenticate anything, even if equality still holds.
(define-fun old () Bool (and (may-allocate a b v closed retryA) (= v2 v)))
(define-fun fresh () Bool (may-allocate a2 b2 v2 closed2 retryA))
(define-fun a3 () Int (ite (and old retryA) 1 a2))
(define-fun b3 () Int (ite (and old (not retryA)) 1 b2))
(define-fun ga3 () Int (+ ga2 (ite (and old retryA) 1 0)))
(define-fun gb3 () Int (+ gb2 (ite (and old (not retryA)) 1 0)))
(define-fun v3 () Int (ite old (bump v2) v2))
; 1-5 invariant, exact accounting, monotonic version/closure, denied stutter.
(push) (assert (not (valid a2 b2 ga2 gb2 v2))) (check-sat) (pop)
(push) (assert (distinct (busy a2 b2) (+ (busy a b) (ite alloc 1 0) (- (ite settle 1 0))))) (check-sat) (pop)
(push) (assert (or (< v2 v) (> v2 vmax))) (check-sat) (pop)
(push) (assert closed) (assert (not closed2)) (check-sat) (pop)
(push) (assert (not enabled)) (assert (or (distinct a a2) (distinct b b2) (distinct ga ga2) (distinct gb gb2) (distinct v v2) (distinct closed closed2))) (check-sat) (pop)
; 6-10 stale prepared commits, direct admission, composed invariant, saturation.
(push) (assert enabled) (assert old) (check-sat) (pop)
(push) (assert old) (assert (not fresh)) (check-sat) (pop)
(push) (assert (not (valid a3 b3 ga3 gb3 v3))) (check-sat) (pop)
(push) (assert (= v vmax)) (assert (or alloc old fresh)) (check-sat) (pop)
(push) (assert (= v2 vmax)) (assert old) (check-sat) (pop)
; 11-15 drain remains possible at saturation, no wrong generation, no
; premature refund, no version reset on settlement, unrelated slot untouched.
(push) (assert (= v vmax)) (assert (or (and (= op 1) (= p 1)) (and (= op 2) (= p 2)))) (assert (= token g)) (assert (not enabled)) (check-sat) (pop)
(push) (assert (or (= op 1) (= op 2))) (assert (distinct token g)) (assert enabled) (check-sat) (pop)
(push) (assert retire) (assert (distinct (busy a2 b2) (busy a b))) (check-sat) (pop)
(push) (assert settle) (assert (distinct g2 g)) (check-sat) (pop)
(push) (assert (or (and firstA (or (distinct b b2) (distinct gb gb2))) (and (not firstA) (or (distinct a a2) (distinct ga ga2))))) (check-sat) (pop)
; 16-21 witnesses: competing last credit, close, saturated drain, final
; generation settlement, retry on reclaimed capacity, denied stale generation.
(push) (assert (and (= a 0) (= b 0) (= cap (+ rest 1)) firstA (not retryA) alloc (may-allocate a b v closed retryA) (not old) (not fresh))) (check-sat) (pop)
(push) (assert (and close (may-allocate a b v closed retryA) (not old) (not fresh))) (check-sat) (pop)
(push) (assert (and (= v vmax) settle (= v2 vmax) (= (busy a2 b2) (- (busy a b) 1)))) (check-sat) (pop)
(push) (assert (and settle (= g gmax) (= p2 3))) (check-sat) (pop)
(push) (assert (and settle firstA (not retryA) (= a 2) (= b 0) (= cap (busy a b)) fresh (not old))) (check-sat) (pop)
(push) (assert (and (= op 2) (= p 2) (< token g) (not enabled))) (check-sat) (pop)
