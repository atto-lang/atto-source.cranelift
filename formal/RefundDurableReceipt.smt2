; One immutable refund identity and positive charge. Durable ledger effect and
; receipt are one atomic transaction; caller acknowledgement is independent.
; Crash/timeout after commit may lose reply but never the durable receipt.
; Authentic identity and no restoration of the durable ledger are assumed.
(set-logic QF_LIA)
(declare-const size Int)
(declare-const used Int)
(declare-const refunded Int)
(declare-const receipt Bool)
(declare-const settled Bool)
(declare-const op Int) ; 0 apply, 1 acknowledge, 2 crash
(declare-const auth Bool)
(declare-const pre-fault Bool)
(assert (> size 0))
(define-fun inv ((u Int) (r Int) (d Bool) (s Bool)) Bool
 (and (>= u 0) (>= r 0) (= (+ u r) size)
      (= r (ite d size 0)) (=> s d)))
(define-fun apply () Bool (and (= op 0) auth (not pre-fault) (not receipt)))
(define-fun ack () Bool (and (= op 1) auth receipt))
(define-fun nu () Int (ite apply (- used size) used))
(define-fun nr () Int (ite apply (+ refunded size) refunded))
(define-fun nd () Bool (or receipt apply))
(define-fun ns () Bool (or settled ack))
(push)(assert (not (inv size 0 false false)))(check-sat)(pop)
(assert (inv used refunded receipt settled))
(push)(assert (not (inv nu nr nd ns)))(check-sat)(pop)
; Once committed, even a retry with a lost acknowledgement cannot refund again.
(push)(assert receipt)(assert (or (distinct nu used) (distinct nr refunded)))(check-sat)(pop)
; Failed or unauthorized operation is inert.
(push)(assert (= op 0))(assert (or pre-fault (not auth)))
(assert (or (distinct nu used) (distinct nr refunded) (distinct nd receipt) (distinct ns settled)))(check-sat)(pop)
; Cannot acknowledge a nonexistent durable receipt.
(push)(assert (not receipt))(assert (not settled))(assert ns)(check-sat)(pop)
; Crash does not alter durable state.
(push)(assert (= op 2))(assert (or (distinct nu used) (distinct nr refunded) (distinct nd receipt) (distinct ns settled)))(check-sat)(pop)
; Successful effect commits its receipt and charge together.
(push)(assert apply)(assert (or (not nd) (distinct nu 0) (distinct nr size)))(check-sat)(pop)
; Durable settlement is monotone.
(push)(assert settled)(assert (not ns))(check-sat)(pop)
; Covers: commit before acknowledgement, retry returns durable receipt, ack.
(push)(assert apply)(assert (not settled))(assert nd)(assert (not ns))(check-sat)(pop)
(push)(assert (= op 0))(assert auth)(assert receipt)(assert (not settled))(assert (not apply))(check-sat)(pop)
(push)(assert ack)(assert (not settled))(assert ns)(check-sat)(pop)
