; Append to ContinuationPinProtocol.smt2 (ranked-progress revision).
; A finite batch of independent abstract slots, with admission irrevocably closed.
; Select one slot for an atomic step; all sibling slots remain unchanged.
; The rest aggregates are induction summaries, not runtime counters or locks.
; No slot reuse, external lease, actual scheduling, fairness or memory-model proof.
(define-fun drain-rank ((s Int)) Int (ite (= s 0) 0 (rank s)))
(define-fun closed-allowed () Bool (and allowed (distinct op 0)))
(define-fun cs () Int (ite closed-allowed ns phase))
(define-fun cf () Bool (ite closed-allowed nf frame))
(define-fun cp () Bool (ite closed-allowed np pin))
(define-fun cw () Bool (ite closed-allowed nw wake))
(define-fun cr () Bool (ite closed-allowed nr receipt))
(define-fun ca () Int (ite closed-allowed na acquired))
(define-fun cd () Int (ite closed-allowed nd released))
(define-fun drain-enabled () Bool
  (or (allowed-op 1) (allowed-op 2) (allowed-op 3) (allowed-op 4)
      (allowed-op 5) (allowed-op 6) (allowed-op 7) (allowed-op 8)
      (allowed-op 9) (allowed-op 10) (allowed-op 11) (allowed-op 12)
      (allowed-op 13)))
(declare-const restSlots Int)
(declare-const restRank Int)
(declare-const restPins Int)
(declare-const restFrames Int)
(declare-const restWakes Int)
(declare-const restReceipts Int)
(declare-const restAcquired Int)
(declare-const restReleased Int)
(assert (and (<= 0 restSlots) (<= 0 restRank (* 8 restSlots))
  (<= 0 restPins restRank) (<= 0 restFrames restRank)
  (<= 0 restWakes restRank) (<= 0 restReceipts restRank)
  (<= 0 restReleased restAcquired restSlots)
  (= (- restAcquired restReleased) restPins)))
(define-fun before-rank () Int (+ restRank (drain-rank phase)))
(define-fun after-rank () Int (+ restRank (drain-rank cs)))
(define-fun live-pins () Int (+ restPins (ite cp 1 0)))
; 43: rank zero is idle or terminal; an already admitted slot costs at most 8.
(push) (assert (or (< (drain-rank phase) 0) (> (drain-rank phase) 8)
  (distinct (= (drain-rank phase) 0) (or (= phase 0) (= phase 13) (= phase 14))))) (check-sat) (pop)
; 44: allocation cannot be admitted after closure, even in an idle slot.
(push) (assert (= op 0)) (assert closed-allowed) (check-sat) (pop)
; 45: closed admission preserves the original full slot invariant.
(push) (assert (not (invariant cs cf cp cw cr ca cd))) (check-sat) (pop)
; 46: denied attempts preserve every selected-slot field.
(push) (assert (not closed-allowed)) (assert (or (distinct cs phase) (distinct cf frame)
  (distinct cp pin) (distinct cw wake) (distinct cr receipt) (distinct ca acquired)
  (distinct cd released))) (check-sat) (pop)
; 47: every active slot has an enabled non-allocation operation.
(push) (assert (> (drain-rank phase) 0)) (assert (not drain-enabled)) (check-sat) (pop)
; 48: every admitted closed step strictly decreases the global sum of ranks.
(push) (assert closed-allowed) (assert (>= after-rank before-rank)) (check-sat) (pop)
; 49: a zero global rank implies no frame, pin, reserved wake or receipt anywhere.
(push) (assert (= after-rank 0)) (assert (or cf cp cw cr (> restFrames 0)
  (> restPins 0) (> restWakes 0) (> restReceipts 0))) (check-sat) (pop)
; 50: aggregate successful acquisitions minus releases equals live pins.
(push) (assert (distinct (- (+ restAcquired ca) (+ restReleased cd)) live-pins)) (check-sat) (pop)
; 51: aggregate rank remains bounded by 8 times the finite slot count;
; selected resources each contribute at most their slot's remaining rank.
(push) (assert (or (< after-rank 0) (> after-rank (* 8 (+ restSlots 1)))
  (> (ite cf 1 0) (drain-rank cs)) (> (ite cp 1 0) (drain-rank cs))
  (> (ite cw 1 0) (drain-rank cs)) (> (ite cr 1 0) (drain-rank cs)))) (check-sat) (pop)
; 52: zero pins alone is insufficient for drain: a receipt may remain.
(push) (assert (= phase 12)) (assert (= restRank 0)) (assert (= op 0))
  (assert (= live-pins 0)) (assert cr) (assert (> after-rank 0)) (check-sat) (pop)
; 53: an idle slot contributes zero and cannot allocate despite active siblings.
(push) (assert (= phase 0)) (assert (= op 0)) (assert (> restRank 0))
  (assert (not closed-allowed)) (assert (= before-rank after-rank)) (check-sat) (pop)
; 54: the maximum rank of an already admitted slot is attainable.
(push) (assert (= phase 1)) (assert (= (drain-rank phase) 8))
  (assert (= op 1)) (assert closed-allowed) (check-sat) (pop)
; 55: a slot can retire while a sibling still has a pin and remaining work.
(push) (assert (= phase 12)) (assert (= op 9)) (assert (> restPins 0))
  (assert closed-allowed) (assert (= cs 13)) (assert (= after-rank restRank)) (check-sat) (pop)
