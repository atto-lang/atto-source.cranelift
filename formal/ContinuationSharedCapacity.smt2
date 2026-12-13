; Append to the pinned single-continuation model. Finite non-reused slots,
; shared logical admission credits, atomic serialized selected-slot steps.
; A credit is charged at allocation until terminal retirement, including
; receipt settlement. Other slots are unchanged. Aggregate sibling counts
; are assumptions about a finite batch, not an actual scheduler refinement.
; No fairness, simultaneous physical execution, weak memory or ABA proof.
(define-fun occupied ((s Int)) Int (ite (or (= s 0) (= s 13) (= s 14)) 0 1))
(declare-const capacity Int)
(declare-const siblings Int)
(declare-const siblingBusy Int)
(declare-const siblingPins Int)
(declare-const siblingReceipts Int)
(declare-const admissionOpen Bool)
(define-fun beforeBusy () Int (+ siblingBusy (occupied phase)))
(assert (and (>= capacity 0) (>= siblings 0)
  (<= 0 siblingBusy siblings) (<= 0 siblingPins siblingBusy)
  (<= 0 siblingReceipts siblingBusy) (<= beforeBusy capacity)))
(define-fun capacityAllowed () Bool
  (and allowed (or (distinct op 0) (and admissionOpen (< beforeBusy capacity)))))
(define-fun bs () Int (ite capacityAllowed ns phase))
(define-fun bf () Bool (ite capacityAllowed nf frame))
(define-fun bp () Bool (ite capacityAllowed np pin))
(define-fun bw () Bool (ite capacityAllowed nw wake))
(define-fun br () Bool (ite capacityAllowed nr receipt))
(define-fun ba () Int (ite capacityAllowed na acquired))
(define-fun bd () Int (ite capacityAllowed nd released))
(define-fun afterBusy () Int (+ siblingBusy (occupied bs)))
(define-fun afterPins () Int (+ siblingPins (ite bp 1 0)))
(define-fun afterReceipts () Int (+ siblingReceipts (ite br 1 0)))
; 1-3: local invariant, capacity bound, and aggregate resource accounting.
(push) (assert (not (invariant bs bf bp bw br ba bd))) (check-sat) (pop)
(push) (assert (or (< afterBusy 0) (> afterBusy capacity) (> afterBusy (+ siblings 1)))) (check-sat) (pop)
(push) (assert (or (> afterPins afterBusy) (> afterReceipts afterBusy))) (check-sat) (pop)
; 4-6: only allocation may increase the charge; only final retirement refunds.
(push) (assert (distinct afterBusy (+ beforeBusy (ite (and capacityAllowed (= op 0)) 1 0) (- (ite (and capacityAllowed (or (= op 9) (= op 13))) 1 0))))) (check-sat) (pop)
(push) (assert (> afterBusy beforeBusy)) (assert (not (and admissionOpen (< beforeBusy capacity) (= op 0)))) (check-sat) (pop)
(push) (assert (< afterBusy beforeBusy)) (assert (or bf bp bw br)) (check-sat) (pop)
; 7-9: full/closed admission denies allocation; denied operations stutter.
(push) (assert (= op 0)) (assert (= beforeBusy capacity)) (assert capacityAllowed) (check-sat) (pop)
(push) (assert (= op 0)) (assert (not admissionOpen)) (assert capacityAllowed) (check-sat) (pop)
(push) (assert (not capacityAllowed)) (assert (or (distinct bs phase) (distinct bf frame) (distinct bp pin) (distinct bw wake) (distinct br receipt) (distinct ba acquired) (distinct bd released) (distinct afterBusy beforeBusy))) (check-sat) (pop)
; 10-12: existing work never needs a new admission credit; receipt is charged.
(push) (assert (distinct op 0)) (assert allowed) (assert (not capacityAllowed)) (check-sat) (pop)
(push) (assert (= bs 12)) (assert (= afterBusy siblingBusy)) (check-sat) (pop)
(push) (assert (= afterBusy 0)) (assert (or bf bp bw br (> siblingPins 0) (> siblingReceipts 0))) (check-sat) (pop)
; 13-17: full sibling, release at capacity, denied closed idle, zero capacity,
; and successful admission with an independently occupied sibling are feasible.
(push) (assert (= phase 0)) (assert (= op 0)) (assert admissionOpen) (assert (= capacity 1)) (assert (= siblingBusy 1)) (assert (not capacityAllowed)) (check-sat) (pop)
(push) (assert (= phase 12)) (assert (= op 9)) (assert (not admissionOpen)) (assert (= beforeBusy capacity)) (assert capacityAllowed) (assert (= afterBusy (- capacity 1))) (check-sat) (pop)
(push) (assert (= phase 0)) (assert (= op 0)) (assert (not admissionOpen)) (assert (< beforeBusy capacity)) (assert (not capacityAllowed)) (check-sat) (pop)
(push) (assert (= capacity 0)) (assert (= phase 0)) (assert (= op 0)) (assert admissionOpen) (assert (not capacityAllowed)) (check-sat) (pop)
(push) (assert (= phase 0)) (assert (= op 0)) (assert admissionOpen) (assert (= capacity 2)) (assert (= siblingBusy 1)) (assert capacityAllowed) (assert (= afterBusy 2)) (check-sat) (pop)
