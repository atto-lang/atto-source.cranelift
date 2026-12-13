; Abstract reusable single slot, fixed owner identity, atomic operations.
; Logical credit remains charged until receipt settlement. Positive finite
; generation bound; exhaustion denies further allocations rather than wrapping.
; No implementation refinement, authentication mechanism or memory-order proof.
(set-logic QF_LIA)
(declare-const limit Int)
(declare-const owner Int)
(declare-const caller Int)
(declare-const token Int)
(declare-const phase Int)
(declare-const generation Int)
(declare-const admissionOpen Bool)
(declare-const op Int)
; phase: 0 idle, 1 live, 2 retired with unsettled receipt, 3 exhausted.
; op: 0 allocate, 1 physically retire, 2 settle receipt; others denied.
(define-fun inv ((s Int) (g Int)) Bool
  (and (<= 0 s 3) (<= 0 g limit)
       (=> (= s 0) (< g limit))
       (=> (or (= s 1) (= s 2)) (> g 0))
       (=> (= s 3) (= g limit))))
(assert (> limit 0))
(assert (inv phase generation))
(define-fun authenticated () Bool (and (= caller owner) (= token generation)))
(define-fun allocate () Bool (and (= op 0) (= phase 0) admissionOpen (< generation limit) (= caller owner)))
(define-fun retire () Bool (and (= op 1) (= phase 1) authenticated))
(define-fun settle () Bool (and (= op 2) (= phase 2) authenticated))
(define-fun allowed () Bool (or allocate retire settle))
(define-fun next-phase () Int
  (ite allocate 1 (ite retire 2 (ite settle (ite (= generation limit) 3 0) phase))))
(define-fun next-gen () Int (ite allocate (+ generation 1) generation))
(define-fun charge ((s Int)) Int (ite (or (= s 1) (= s 2)) 1 0))
; Safety obligations: counterexamples must be UNSAT.
; 1 initial state; 2 inductive preservation; 3 no wrap/rollback.
(push) (assert (not (inv 0 0))) (check-sat) (pop)
(push) (assert (not (inv next-phase next-gen))) (check-sat) (pop)
(push) (assert (or (< next-gen generation) (> next-gen limit))) (check-sat) (pop)
; 4 exact generation update; 5 denied stutter.
(push) (assert (distinct next-gen (+ generation (ite allocate 1 0)))) (check-sat) (pop)
(push) (assert (not allowed)) (assert (or (distinct phase next-phase) (distinct generation next-gen))) (check-sat) (pop)
; 6 no reuse while live or receipt outstanding; 7 stale receipt denied.
(push) (assert (or (= phase 1) (= phase 2))) (assert allocate) (check-sat) (pop)
(push) (assert (or (= op 1) (= op 2))) (assert (< token generation)) (assert allowed) (check-sat) (pop)
; 8 wrong owner denied, even when generation matches.
(push) (assert (distinct caller owner)) (assert allowed) (check-sat) (pop)
; 9 exhausted slot has no allowed operation; 10 closed admission denies allocate.
(push) (assert (= phase 3)) (assert allowed) (check-sat) (pop)
(push) (assert (not admissionOpen)) (assert allocate) (check-sat) (pop)
; 11 exact charge accounting; 12 physical retirement retains charge.
(push) (assert (distinct (charge next-phase) (+ (charge phase) (ite allocate 1 0) (- (ite settle 1 0))))) (check-sat) (pop)
(push) (assert retire) (assert (distinct (charge next-phase) 1)) (check-sat) (pop)
; 13 receipt refund cannot precede authorized settlement.
(push) (assert (< (charge next-phase) (charge phase))) (assert (not settle)) (check-sat) (pop)
; 14 maximum-generation settlement permanently exhausts the slot.
(push) (assert settle) (assert (= generation limit)) (assert (distinct next-phase 3)) (check-sat) (pop)
; 15 exact nonterminal settlement returns to idle without resetting generation.
(push) (assert settle) (assert (< generation limit)) (assert (or (distinct next-phase 0) (distinct next-gen generation))) (check-sat) (pop)
; 16-21 nonvacuity witnesses: first allocation, later generation, stale denial,
; wrong owner denial, settlement after closure, exhaustion at limit.
(push) (assert (= generation 0)) (assert allocate) (check-sat) (pop)
(push) (assert (> generation 0)) (assert allocate) (check-sat) (pop)
(push) (assert (= phase 2)) (assert (= op 2)) (assert (= caller owner)) (assert (= token (- generation 1))) (assert (not allowed)) (check-sat) (pop)
(push) (assert (= phase 2)) (assert (= op 2)) (assert (= token generation)) (assert (distinct caller owner)) (assert (not allowed)) (check-sat) (pop)
(push) (assert (not admissionOpen)) (assert settle) (assert (< generation limit)) (check-sat) (pop)
(push) (assert settle) (assert (= generation limit)) (assert (= next-phase 3)) (check-sat) (pop)
