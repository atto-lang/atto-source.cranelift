; Static attachment topology for one arbitrary (package, namespace, actor) key.
; Each immutable authenticated declaration is classified exactly once as a
; local owner candidate, a local state attachment, or unrelated.  The owner
; classifier admits only canonical declare-actor headers; schema validity is
; a separate premise. No source authentication, runtime authority, or hash-map
; refinement follows from this abstract induction.
(set-logic QF_LIA)
(declare-const n Int)
(declare-const owners Int)
(declare-const eligible Int)
(declare-const attachments Int)
(declare-const valid Int)
(declare-const oc Int)
(declare-const ac Int)
(declare-const ov Bool)
(declare-const av Bool)
(declare-const localOwner Bool)
(declare-const canonical Bool)
(declare-const localAttachment Bool)
(declare-const schemaOK Bool)
(declare-const complete Bool)
(declare-const pinsOK Bool)
(declare-const scopeOK Bool)
(define-fun sat2 ((x Int)) Int (ite (> x 1) 2 x))
(define-fun inv ((n Int) (o Int) (e Int) (a Int) (v Int) (oc Int) (ac Int) (ov Bool) (av Bool)) Bool
  (and (<= 0 e) (<= e o) (<= 0 v) (<= v a) (<= (+ o a) n)
       (= oc (sat2 o)) (= ac (sat2 a)) (= ov (> e 0)) (= av (> v 0))))
(define-fun o2 () Int (+ owners (ite localOwner 1 0)))
(define-fun e2 () Int (+ eligible (ite (and localOwner canonical) 1 0)))
(define-fun a2 () Int (+ attachments (ite localAttachment 1 0)))
(define-fun v2 () Int (+ valid (ite (and localAttachment schemaOK) 1 0)))
(define-fun oc2 () Int (sat2 (+ oc (ite localOwner 1 0))))
(define-fun ac2 () Int (sat2 (+ ac (ite localAttachment 1 0))))
(define-fun ov2 () Bool (or ov (and localOwner canonical)))
(define-fun av2 () Bool (or av (and localAttachment schemaOK)))
(define-fun publish () Bool (and pinsOK scopeOK complete (= oc 1) ov (= ac 1) av))
; Base and arbitrary finite scan step (disjoint declaration kinds).
(push) (assert (not (inv 0 0 0 0 0 0 0 false false))) (check-sat) (pop)
(push) (assert (inv n owners eligible attachments valid oc ac ov av))
       (assert (not (and localOwner localAttachment)))
       (assert (not (inv (+ n 1) o2 e2 a2 v2 oc2 ac2 ov2 av2))) (check-sat) (pop)
; Publication requires exactly one canonical owner and one valid attachment.
(push) (assert (inv n owners eligible attachments valid oc ac ov av))
       (assert publish) (assert (or (not (= owners 1)) (not (= eligible 1)))) (check-sat) (pop)
(push) (assert (inv n owners eligible attachments valid oc ac ov av))
       (assert publish) (assert (or (not (= attachments 1)) (not (= valid 1)))) (check-sat) (pop)
(push) (assert publish) (assert (or (not pinsOK) (not scopeOK) (not complete))) (check-sat) (pop)
; No local canonical evidence from a foreign declaration, regardless of its contents.
(push) (assert (not localOwner)) (assert canonical) (assert (not (= e2 eligible))) (check-sat) (pop)
(push) (assert (not localAttachment)) (assert schemaOK) (assert (not (= v2 valid))) (check-sat) (pop)
; Monotone saturated duplicate denial.
(push) (assert (= oc 2)) (assert (not (= oc2 2))) (check-sat) (pop)
(push) (assert (= ac 2)) (assert (not (= ac2 2))) (check-sat) (pop)
; Nonvacuity: large snapshots and two distinct declarations are possible.
(push) (assert (inv n owners eligible attachments valid oc ac ov av)) (assert (> n 1000000)) (assert publish) (check-sat) (pop)
; Mutants: accept duplicate owner/attachment; count foreign canonical owner;
; ignore owner kind; publish before pins or full scan.
(push) (assert (inv n owners eligible attachments valid oc ac ov av)) (assert (> owners 1)) (assert ov) (assert (= ac 1)) (assert av) (check-sat) (pop)
(push) (assert (inv n owners eligible attachments valid oc ac ov av)) (assert (= oc 1)) (assert ov) (assert (> attachments 1)) (assert av) (check-sat) (pop)
(push) (assert (inv n owners eligible attachments valid oc ac ov av)) (assert (= owners 0)) (assert (not localOwner)) (assert canonical) (assert (= (+ eligible (ite canonical 1 0)) 1)) (check-sat) (pop)
(push) (assert (inv n owners eligible attachments valid oc ac ov av)) (assert (= oc 1)) (assert (not ov)) (assert (= ac 1)) (assert av) (check-sat) (pop)
(push) (assert (inv n owners eligible attachments valid oc ac ov av)) (assert (= oc 1)) (assert ov) (assert (= ac 1)) (assert av) (assert (not pinsOK)) (assert (not complete)) (check-sat) (pop)
