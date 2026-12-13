; Atomic reference for cancellation versus root completion, one execution.
; State (remaining, active, cancelled, outcome). Outcome 0 pending, 1 success,
; 2 cancelled. Drain acknowledgment is a distinct action from cancellation.
; No wall-clock liveness or concurrent implementation refinement claim.
(set-logic QF_LIA)
(declare-const r Int)
(declare-const a Bool)
(declare-const c Bool)
(declare-const o Int)
(define-fun inv ((r Int) (a Bool) (c Bool) (o Int)) Bool
  (and (>= r 0) (=> a (> r 0)) (<= 0 o) (<= o 2)
       (=> (distinct o 0) (and (= r 0) (not a) (= o (ite c 2 1))))))
(assert (inv r a c o))
; Operations: 0 begin, 1 acknowledge, 2 cancel, 3 settle.
(define-fun begin ((r Int) (a Bool) (o Int) (op Int)) Bool (and (= o 0) (= op 0) (> r 0) (not a)))
(define-fun ack ((a Bool) (o Int) (op Int)) Bool (and (= o 0) (= op 1) a))
(define-fun nr ((r Int) (a Bool) (o Int) (op Int)) Int (ite (ack a o op) (- r 1) r))
(define-fun na ((r Int) (a Bool) (o Int) (op Int)) Bool (or (begin r a o op) (and a (not (ack a o op)))))
(define-fun nc ((c Bool) (o Int) (op Int)) Bool (or c (and (= o 0) (= op 2))))
(define-fun publish ((r Int) (a Bool) (o Int) (op Int)) Bool
  (and (= o 0) (= op 3) (= r 0) (not a)))
(define-fun no ((r Int) (a Bool) (c Bool) (o Int) (op Int)) Int
  (ite (publish r a o op) (ite c 2 1) o))
(declare-const op Int)
(declare-const op2 Int)
(define-fun r1 () Int (nr r a o op))
(define-fun a1 () Bool (na r a o op))
(define-fun c1 () Bool (nc c o op))
(define-fun o1 () Int (no r a c o op))
(define-fun r2 () Int (nr r1 a1 o1 op2))
(define-fun a2 () Bool (na r1 a1 o1 op2))
(define-fun c2 () Bool (nc c1 o1 op2))
(define-fun o2 () Int (no r1 a1 c1 o1 op2))
; 1 invariant, 2 terminal absorption, 3 cancellation never drains.
(push)(assert (not (inv r1 a1 c1 o1)))(check-sat)(pop)
(push)(assert (distinct o 0))(assert (or (distinct r1 r) (distinct a1 a) (distinct c1 c) (distinct o1 o)))(check-sat)(pop)
(push)(assert (= op 2))(assert (or (distinct r1 r) (distinct a1 a) (distinct o1 o)))(check-sat)(pop)
; 4 cancel then settle when quiescent: cancelled outcome.
(push)(assert (= o 0))(assert (= r 0))(assert (= op 2))(assert (= op2 3))(assert (or (not c2) (distinct o2 2)))(check-sat)(pop)
; 5 settle then cancel when quiescent: successful completion wins if not cancelled.
(push)(assert (= o 0))(assert (= r 0))(assert (not c))(assert (= op 3))(assert (= op2 2))(assert (or c2 (distinct o2 1)))(check-sat)(pop)
; 6 with obligations remaining neither ordering publishes completion.
(push)(assert (> r 0))(assert (or (and (= op 2) (= op2 3)) (and (= op 3) (= op2 2))))(assert (or (distinct o2 0) (not c2) (distinct r2 r) (distinct a2 a)))(check-sat)(pop)
; 7 cancel and ack commute while an obligation is active.
(push)(assert a)(assert (or (and (= op 2) (= op2 1)) (and (= op 1) (= op2 2))))(assert (or (distinct r2 (- r 1)) a2 (not c2) (distinct o2 0)))(check-sat)(pop)
; 8 repeated settle cannot change published outcome.
(push)(assert (= op 3))(assert (= op2 3))(assert (distinct o1 o2))(check-sat)(pop)
; 9 no two publications in any two adjacent steps.
(push)(assert (publish r a o op))(assert (publish r1 a1 o1 op2))(check-sat)(pop)
; 10-13 nonvacuity: both competing orders, blocked settlement, cancel/ack.
(push)(assert (= o 0))(assert (= r 0))(assert (not c))(assert (= op 2))(assert (= op2 3))(assert (= o2 2))(check-sat)(pop)
(push)(assert (= o 0))(assert (= r 0))(assert (not c))(assert (= op 3))(assert (= op2 2))(assert (= o2 1))(check-sat)(pop)
(push)(assert (> r 0))(assert (= op 2))(assert (= op2 3))(assert (= o2 0))(check-sat)(pop)
(push)(assert a)(assert (= op 2))(assert (= op2 1))(assert (= r2 (- r 1)))(assert c2)(check-sat)(pop)
