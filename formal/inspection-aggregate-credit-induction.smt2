; Abstract aggregate inspection accounting, arbitrary finite grant and slot capacities.
; Each successful operation changes one authenticated request; identity admission is
; a separate premise. No Java memory ordering, timer progress or backend refinement.
(set-logic QF_LIA)
(declare-const G Int)
(declare-const C Int)
(declare-const q Int)
(declare-const r Int)
(declare-const v Int)
(declare-const d Int)
(declare-const a Int)
(declare-const g Int)
(declare-const c Int)
(declare-const op Int)
; op: admit=0, start=1, queued timeout=2, running finish=3,
; revoked drain=4, queued reject=5, running timeout=6, denied admission=7.
(define-fun inv ((q Int) (r Int) (v Int) (d Int) (a Int) (g Int) (c Int)) Bool
  (and (> G 0) (> C 0) (>= q 0) (>= r 0) (>= v 0) (>= d 0)
       (= a (+ q r v d)) (= g (+ q r)) (= c (+ q r v))
       (<= 0 g) (<= g G) (<= 0 c) (<= c C)))
(define-fun pre () Bool
  (and (inv q r v d a g c)
       (or (and (= op 0) (< g G) (< c C))
           (and (= op 1) (> q 0)) (and (= op 2) (> q 0))
           (and (= op 3) (> r 0)) (and (= op 4) (> v 0))
           (and (= op 5) (> q 0)) (and (= op 6) (> r 0))
           (and (= op 7) (or (= g G) (= c C))))))
(define-fun qn () Int (+ q (ite (= op 0) 1 (ite (or (= op 1) (= op 2) (= op 5)) (- 1) 0))))
(define-fun rn () Int (+ r (ite (= op 1) 1 (ite (= op 3) (- 1) 0))))
(define-fun vn () Int (+ v (ite (= op 2) 1 (ite (= op 4) (- 1) 0))))
(define-fun dn () Int (+ d (ite (or (= op 3) (= op 4) (= op 5)) 1 0)))
(define-fun an () Int (+ a (ite (= op 0) 1 0)))
(define-fun gn () Int (+ g (ite (= op 0) 1 (ite (or (= op 2) (= op 3) (= op 5)) (- 1) 0))))
(define-fun cn () Int (+ c (ite (= op 0) 1 (ite (or (= op 3) (= op 4) (= op 5)) (- 1) 0))))
; Initial state, preservation, credit debt, timeout and rejection obligations.
(push) (assert (> G 0)) (assert (> C 0)) (assert (not (inv 0 0 0 0 0 0 0))) (check-sat) (pop)
(push) (assert pre) (assert (not (inv qn rn vn dn an gn cn))) (check-sat) (pop)
(push) (assert pre) (assert (distinct (- cn gn) vn)) (check-sat) (pop)
(push) (assert pre) (assert (= op 2)) (assert (or (distinct cn c) (distinct gn (- g 1)) (distinct dn d))) (check-sat) (pop)
(push) (assert pre) (assert (= op 4)) (assert (or (distinct gn g) (distinct cn (- c 1)) (distinct dn (+ d 1)))) (check-sat) (pop)
(push) (assert pre) (assert (= op 6)) (assert (or (distinct gn g) (distinct cn c) (distinct rn r))) (check-sat) (pop)
(push) (assert pre) (assert (= op 7)) (assert (or (distinct qn q) (distinct rn r) (distinct vn v) (distinct dn d) (distinct an a) (distinct gn g) (distinct cn c))) (check-sat) (pop)
; Nonvacuity: revoked debt alongside two active grants, capacity rejection, old drain.
(push) (assert pre) (assert (= op 0)) (assert (> v 0)) (assert (> g 0)) (check-sat) (pop)
(push) (assert pre) (assert (= op 7)) (assert (< g G)) (assert (= c C)) (assert (> v 0)) (check-sat) (pop)
(push) (assert pre) (assert (= op 4)) (assert (> g 0)) (check-sat) (pop)
; Mutants: early credit return, old drain also releases another grant, running timeout releases grant.
(push) (assert pre) (assert (= op 2)) (assert (not (inv qn rn vn dn an gn (- cn 1)))) (check-sat) (pop)
(push) (assert pre) (assert (= op 4)) (assert (> g 0)) (assert (not (inv qn rn vn dn an (- gn 1) cn))) (check-sat) (pop)
(push) (assert pre) (assert (= op 6)) (assert (not (inv qn rn vn dn an (- gn 1) cn))) (check-sat) (pop)
; Mutants: omit slot-cap check, duplicate drain without outstanding revoked debt.
(push) (assert (inv q r v d a g c)) (assert (= op 0)) (assert (< g G)) (assert (= c C)) (assert (not (inv qn rn vn dn an gn cn))) (check-sat) (pop)
(push) (assert (inv q r v d a g c)) (assert (= op 4)) (assert (= v 0)) (assert (not (inv qn rn vn dn an gn cn))) (check-sat) (pop)
