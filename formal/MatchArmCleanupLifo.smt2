; Abstract single pending arm, arbitrary finite LIFO cleanup plan.
; Obligation identity = (arm epoch, slot index); payload labels may repeat.
; Atomic sequential steps; no compiler refinement, nested pending arm, or liveness claim.
(set-logic QF_AUFLIA)
(declare-const epoch Int)
(declare-const pending Bool)
(declare-const total Int)
(declare-const remaining Int)
(declare-const active Bool)
(declare-const slot Int)
(declare-const plan (Array Int Int))
(declare-const supplied-plan (Array Int Int))
(declare-const payload Int)
(declare-const supplied Int)
(declare-const count Int)
(declare-const action Int)
(declare-const receipt-epoch Int)
(declare-const receipt-slot Int)
(declare-const receipt-label Int)
(define-fun inv ((e Int) (p Bool) (n Int) (r Int) (a Bool) (s Int)) Bool
  (and (>= e 0)
    (ite p (and (> e 0) (>= n 0) (<= 0 r) (<= r n)
                (ite a (and (> r 0) (= s (- r 1))) (= s (- 1))))
           (and (= n 0) (= r 0) (not a) (= s (- 1))))))
(assert (inv epoch pending total remaining active slot))
; 0 start, 1 begin top cleanup, 2 acknowledge, 3 join, 4 suspend/no-op.
(define-fun start () Bool (and (= action 0) (not pending) (>= count 0)))
(define-fun begin () Bool (and (= action 1) pending (not active) (> remaining 0)))
(define-fun ack () Bool (and (= action 2) pending active (= receipt-epoch epoch)
                              (= receipt-slot slot) (= receipt-label (select plan slot))))
(define-fun join () Bool (and (= action 3) pending (not active) (= remaining 0)))
(define-fun ne () Int (ite start (+ epoch 1) epoch))
(define-fun np () Bool (or start (and pending (not join))))
(define-fun nn () Int (ite start count (ite join 0 total)))
(define-fun nr () Int (ite start count (ite join 0 (ite ack (- remaining 1) remaining))))
(define-fun na () Bool (or begin (and active (not ack))))
(define-fun ns () Int (ite begin (- remaining 1) (ite ack (- 1) slot)))
(define-fun nm () (Array Int Int) (ite start supplied-plan plan))
(define-fun nv () Int (ite start supplied payload))
; Base and inductive safety.
(push)(assert (not (inv 0 false 0 0 false (- 1))))(check-sat)(pop)
(push)(assert (not (inv ne np nn nr na ns)))(check-sat)(pop)
; Begin selects the exact top position, retaining the plan and return value.
(push)(assert begin)(assert (or (not na) (distinct ns (- remaining 1)) (distinct nr remaining) (distinct nm plan) (distinct nv payload)))(check-sat)(pop)
; Only the current top receipt can discharge one obligation.
(push)(assert ack)(assert (or (distinct receipt-slot (- remaining 1)) (distinct receipt-epoch epoch) (distinct receipt-label (select plan (- remaining 1))) (distinct nr (- remaining 1)) na (distinct nm plan) (distinct nv payload)))(check-sat)(pop)
; Reject any stale epoch, incorrect slot, or incorrect label without changing state.
(push)(assert (= action 2))(assert (or (distinct receipt-epoch epoch) (distinct receipt-slot slot) (distinct receipt-label (select plan slot))))(assert (or (distinct nr remaining) (distinct na active) (distinct ns slot) (distinct nm plan) (distinct nv payload)))(check-sat)(pop)
; No early join and no join while an obligation is in flight.
(push)(assert join)(assert (or (> remaining 0) active np (distinct nv payload)))(check-sat)(pop)
; Suspension preserves every modeled field, including in-flight identity.
(push)(assert (= action 4))(assert (or (distinct ne epoch) (distinct np pending) (distinct nn total) (distinct nr remaining) (distinct na active) (distinct ns slot) (distinct nm plan) (distinct nv payload)))(check-sat)(pop)
; Plan cannot be overwritten while pending; new arm gets a fresh epoch.
(push)(assert pending)(assert (or start (distinct nm plan) (distinct ne epoch) (distinct nv payload)))(check-sat)(pop)
(push)(assert start)(assert (or (distinct ne (+ epoch 1)) (distinct nm supplied-plan) (distinct nr count) (distinct nv supplied)))(check-sat)(pop)
; Duplicate acknowledge after completion cannot discharge another obligation.
(push)(assert (= action 2))(assert (not active))(assert (or (distinct nr remaining) (distinct na active) (distinct ns slot)))(check-sat)(pop)
; Controls: valid top receipt; lower same-label receipt denied; stale epoch denied; suspended active state reachable in invariant.
(push)(assert ack)(assert (> remaining 1))(check-sat)(pop)
(push)(assert (= action 2))(assert pending)(assert active)(assert (> remaining 1))(assert (= receipt-slot (- slot 1)))(assert (= receipt-epoch epoch))(assert (= receipt-label (select plan slot)))(assert (= (select plan receipt-slot) receipt-label))(assert (not ack))(check-sat)(pop)
(push)(assert (= action 2))(assert pending)(assert active)(assert (= receipt-slot slot))(assert (= receipt-label (select plan slot)))(assert (= receipt-epoch (- epoch 1)))(assert (not ack))(check-sat)(pop)
(push)(assert (= action 4))(assert active)(assert na)(check-sat)(pop)
