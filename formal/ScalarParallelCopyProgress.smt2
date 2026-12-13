; Aggregate finite dependency scheduler progress.
; p unique pending destinations, c distinct pending destinations referenced by
; pending operands, e external/literal operands, t saved-temp operands.
; Each pending assignment has one operand. Hence c <= p-e-t.
; Ready destinations count p-c. Under saturation all internal operands are
; distinct by the finite pigeonhole principle. Self copies removed initially.
; This is a count abstraction: not a machine-code or graph refinement proof.
(set-logic QF_LIA)
(declare-const p Int)
(declare-const c Int)
(declare-const e Int)
(declare-const t Int)
(declare-const op Int)
(declare-const kind Int)
(declare-const drop Int)
(define-fun inv ((a Int)(b Int)(x Int)(y Int)) Bool
  (and (>= a 0)(>= b 0)(>= x 0)(>= y 0)(<= b (- a x y)) (=> (> (- a x y) 0) (> b 0))))
(define-fun rank ((a Int)(y Int)) Int (+ (* 2 a) (ite (= y 0) 1 0)))
(assert (inv p c e t))
; A ready move consumes one operand. An internal operand removes its source
; from the distinct count iff it was the last reference; a saturated inventory
; cannot have duplicate references, so drop must be one.
(define-fun move () Bool
  (and (= op 0) (> p c)
    (or (and (= kind 0) (> (- p e t) 0) (> c 0)
             (<= 0 drop 1) (=> (= c (- p e t)) (= drop 1)) (=> (> (- p e t 1) 0) (> (- c drop) 0)))
        (and (= kind 1) (> e 0) (= drop 0))
        (and (= kind 2) (> t 0) (= drop 0)))))
; With no ready node, p=c and all operands reference distinct pending nodes.
; Saving one source removes one covered node and creates one temp reference.
(define-fun save () Bool (and (= op 1) (> p 0) (= p c) (= t 0)))
(define-fun enabled () Bool (or move save))
(define-fun p2 () Int (- p (ite move 1 0)))
(define-fun c2 () Int (- c (ite save 1 0) (ite move drop 0)))
(define-fun e2 () Int (- e (ite (and move (= kind 1)) 1 0)))
(define-fun t2 () Int (+ t (ite save 1 0) (- (ite (and move (= kind 2)) 1 0))))
; 1-2: initial inventory and induction.
(push)(assert (>= p 0))(assert (not (inv p p 0 0)))(check-sat)(pop)
(push)(assert (not (inv p2 c2 e2 t2)))(check-sat)(pop)
; 3-5: saturation excludes external and temporary sources; no second temp;
; successful cycle break opens exactly one ready destination.
(push)(assert (= p c))(assert (or (> e 0)(> t 0)))(check-sat)(pop)
(push)(assert save)(assert (> t 0))(check-sat)(pop)
(push)(assert save)(assert (distinct (- p2 c2) 1))(check-sat)(pop)
; 6-9: any enabled operation decreases rank; no enabled step at empty;
; denied operations stutter; temp debt absent at completion.
(push)(assert enabled)(assert (>= (rank p2 t2) (rank p t)))(check-sat)(pop)
(push)(assert (= p 0))(assert enabled)(check-sat)(pop)
(push)(assert (not enabled))(assert (or (distinct p p2)(distinct c c2)(distinct e e2)(distinct t t2)))(check-sat)(pop)
(push)(assert (= p2 0))(assert (> t2 0))(check-sat)(pop)
; 10: explicit abstract choice is enabled whenever pending work remains.
(push)(assert (> p 0))
(assert (= op (ite (> p c) 0 1)))
(assert (= kind (ite (> e 0) 1 (ite (> t 0) 2 0))))
(assert (= drop (ite (and (= kind 0) (= c (- p e t))) 1 0)))
(assert (not enabled))(check-sat)(pop)
; 11-13: feasibility of saturated cycle break, ordinary move, final temp move.
(push)(assert (and (= p 2) (= c 2) save))(check-sat)(pop)
(push)(assert (and (> p c) (= kind 0) move))(check-sat)(pop)
(push)(assert (and (= p 1) (= t 1) (= kind 2) move (= p2 0)))(check-sat)(pop)
