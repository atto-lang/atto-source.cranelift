; Exact worst-case transition count for the atomic STOP aggregate model.
; Assumptions: finite accepted work, no new admission or precheck, one caller,
; enabled drain and completion operations. Not a runtime or wall-clock proof.
(set-logic QF_LIA)
(declare-const A Int)
(declare-const Q Int)
(declare-const C Int)
(declare-const q Int)
(declare-const r Int)
(declare-const d Int)
(declare-const o Int)
(declare-const w Int)
(declare-const p Int)
(declare-const u Int) ; 1 if selected STOP caller has not returned, else 0
(assert (and (>= A 0) (> Q 0) (> C 0)))
(define-fun valid ((q Int) (r Int) (d Int) (o Int) (w Int) (p Int) (u Int)) Bool
  (and (<= 0 q) (<= q Q) (>= r 0) (>= d 0) (>= o 0)
       (<= (+ q r d o) A) (<= 0 w) (<= w C) (>= p 0)
       (<= (+ r p) w) (<= 0 u) (<= u 1)
       (=> (= u 0) (and (= q 0) (= d 0)))))
(define-fun rank ((q Int) (r Int) (d Int) (o Int) (w Int) (p Int) (u Int)) Int
  (+ (* 2 q) r d o w p u))
(define-fun m () Int (ite (<= A Q) A Q))
(define-fun bound () Int (+ A m (* 2 C) 1))
(define-fun R () Int (rank q r d o w p u))
(assert (valid q r d o w p u))
; Upper bound over every invariant-admitted state.
(push) (assert (> R bound)) (check-sat) (pop)
; A symbolic maximizing state exists for every valid parameter triple:
; q=m, r=0, own debt=A-m, other debt=0, w=p=C, caller pending.
(push) (assert (not (valid m 0 (- A m) 0 C C 1))) (check-sat) (pop)
(push) (assert (not (= (rank m 0 (- A m) 0 C C 1) bound))) (check-sat) (pop)
; Construct a claim-free path: remove queue, settle debts, finish running work,
; abandon prechecks, exit carriers, return. Each action costs one rank unit.
(define-fun nq () Int (ite (> q 0) (- q 1) q))
(define-fun nr () Int (ite (and (= q 0) (= d 0) (= o 0) (> r 0)) (- r 1) r))
(define-fun nd () Int (ite (> q 0) (+ d 1) (ite (> d 0) (- d 1) d)))
(define-fun no () Int (ite (and (= q 0) (= d 0) (> o 0)) (- o 1) o))
(define-fun np () Int (ite (and (= q 0) (= d 0) (= o 0) (= r 0) (> p 0)) (- p 1) p))
(define-fun nw () Int (ite (and (= q 0) (= d 0) (= o 0) (= r 0) (= p 0) (> w 0)) (- w 1) w))
(define-fun nu () Int (ite (and (= q 0) (= d 0) (= o 0) (= r 0) (= p 0) (= w 0)) 0 u))
(push) (assert (> R 0)) (assert (not (valid nq nr nd no nw np nu))) (check-sat) (pop)
(push) (assert (> R 0)) (assert (not (= (rank nq nr nd no nw np nu) (- R 1)))) (check-sat) (pop)
; Exact loss of rank for every guarded step of the original aggregate model.
(define-fun bad-step () Bool
 (or (and (> q 0) (> p 0) (not (= (rank (- q 1) (+ r 1) d o w (- p 1) u) (- R 2))))
     (and (> q 0) (= u 1) (not (= (rank (- q 1) r (+ d 1) o w p u) (- R 1))))
     (and (> q 0) (not (= (rank (- q 1) r d (+ o 1) w p u) (- R 1))))
     (and (> d 0) (not (= (rank q r (- d 1) o w p u) (- R 1))))
     (and (> o 0) (not (= (rank q r d (- o 1) w p u) (- R 1))))
     (and (> r 0) (not (= (rank q (- r 1) d o w p u) (- R 1))))
     (and (> p 0) (not (= (rank q r d o w (- p 1) u) (- R 1))))
     (and (> w (+ r p)) (not (= (rank q r d o (- w 1) p u) (- R 1))))
     (and (= u 1) (= q 0) (= d 0) (not (= (rank q r d o w p 0) (- R 1))))))
(push) (assert bad-step) (check-sat) (pop)
; Nonvacuity and a deliberately too-small bound must have witnesses.
(push) (assert (= A 8)) (assert (= Q 4)) (assert (= C 4)) (assert (= R bound)) (check-sat) (pop)
(push) (assert (> R (- bound 1))) (check-sat) (pop)
