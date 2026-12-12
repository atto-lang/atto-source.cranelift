; MODEL_ONLY: serialized transition contract for one actor, two workers.
; 0 ready, 1 running, 2 parked, 3 terminal. Owner -1 means no carrier.
; A park creates a fresh suspension epoch. At exhaustion, park is denied.
; Cancellation of a running actor is outside this model (needs physical exit).
(set-logic QF_LIA)
(declare-const p Int)
(declare-const owner Int)
(declare-const epoch Int)
(declare-const cap Int)
(declare-const w Int)
(declare-const ticket Int)
(declare-const op Int)
; operations: 0 claim, 1 park, 2 wake, 3 finish, 4 cancel idle
(define-fun valid ((q Int) (o Int) (e Int)) Bool
 (and (<= 0 q) (<= q 3) (<= 0 e) (<= e cap)
      (ite (= q 1) (and (<= 0 o) (<= o 1)) (= o (- 1)))))
(assert (and (<= 1 cap) (valid p owner epoch) (<= 0 w) (<= w 1)
             (<= 0 op) (<= op 4)))
(define-fun claim () Bool (and (= op 0) (= p 0)))
(define-fun park () Bool (and (= op 1) (= p 1) (= owner w) (< epoch cap)))
(define-fun wake () Bool (and (= op 2) (= p 2) (= ticket epoch)))
(define-fun finish () Bool (and (= op 3) (= p 1) (= owner w)))
(define-fun cancel () Bool (and (= op 4) (or (= p 0) (= p 2))))
(define-fun accepted () Bool (or claim park wake finish cancel))
(define-fun next-p () Int (ite claim 1 (ite park 2 (ite wake 0 (ite (or finish cancel) 3 p)))))
(define-fun next-owner () Int (ite claim w (ite (or park finish cancel wake) (- 1) owner)))
(define-fun next-epoch () Int (ite park (+ epoch 1) epoch))
; 1 inductive validity
(push)(assert (not (valid next-p next-owner next-epoch)))(check-sat)(pop)
; 2 rejection atomicity
(push)(assert (and (not accepted) (or (distinct p next-p) (distinct owner next-owner) (distinct epoch next-epoch))))(check-sat)(pop)
; 3 no second claim while running
(push)(assert (and (= p 1) claim))(check-sat)(pop)
; 4 no foreign carrier park/finish
(push)(assert (and (= p 1) (distinct owner w) (or park finish)))(check-sat)(pop)
; 5 no stale wake
(push)(assert (and (distinct ticket epoch) wake))(check-sat)(pop)
; 6 terminal absorption
(push)(assert (and (= p 3) accepted))(check-sat)(pop)
; 7 no epoch reuse or wrap on park
(push)(assert (and park (or (<= next-epoch epoch) (> next-epoch cap))))(check-sat)(pop)
; 8 valid wake publishes ready work, never executing ownership
(push)(assert (and wake (or (distinct next-p 0) (distinct next-owner (- 1)))))(check-sat)(pop)
; controls: legitimate wake, distinct-carrier migration claim, exhausted park rejection
(push)(assert wake)(check-sat)(pop)
(push)(assert (and claim (= w 1)))(check-sat)(pop)
(push)(assert (and (= p 1) (= owner w) (= op 1) (= epoch cap) (not accepted)))(check-sat)(pop)
; mutation witnesses: ignoring ticket, ignoring current owner, ignoring exhaustion
(push)(assert (and (= op 2) (= p 2) (distinct ticket epoch)))(check-sat)(pop)
(push)(assert (and (= op 1) (= p 1) (distinct owner w) (< epoch cap)))(check-sat)(pop)
(push)(assert (and (= op 1) (= p 1) (= owner w) (= epoch cap) (> (+ epoch 1) cap)))(check-sat)(pop)
