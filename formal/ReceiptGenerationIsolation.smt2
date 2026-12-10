; Single slot projection of serialized native receipt ledger; owner and slot
; identities are abstract stable values, and physical reclamation is assumed.
(set-logic QF_LIA)
(declare-const active Bool)
(declare-const generation Int)
(declare-const maxGen Int)
(declare-const owner Int)
(declare-const slot Int)
(declare-const receiptOwner Int)
(declare-const receiptSlot Int)
(declare-const receiptGen Int)
(declare-const charge Int)
(declare-const peer Int)
(declare-const cap Int)
(declare-const request Int)
(assert (and (> maxGen 1) (<= 1 generation maxGen)
             (<= 0 peer cap) (<= 0 charge) (<= (+ peer charge) cap)
             (<= 0 request) (=> (not active) (= charge 0))
             (=> active (< generation maxGen))))
(define-fun ack () Bool (and active (= receiptOwner owner) (= receiptSlot slot) (= receiptGen generation)))
(define-fun reserve () Bool (and (not active) (< generation maxGen) (<= request (- cap peer))))
(define-fun afterGen () Int (ite ack (+ generation 1) generation))
(define-fun afterCharge () Int (ite ack 0 charge))
(define-fun afterActive () Bool (and active (not ack)))
; 1: stale receipt cannot be accepted.
(push)(assert (< receiptGen generation))(assert ack)(check-sat)(pop)
; 2: foreign owner cannot be accepted.
(push)(assert (distinct receiptOwner owner))(assert ack)(check-sat)(pop)
; 3: wrong slot cannot be accepted.
(push)(assert (distinct receiptSlot slot))(assert ack)(check-sat)(pop)
; 4: acknowledgement cannot wrap or exceed generation limit.
(push)(assert ack)(assert (> afterGen maxGen))(check-sat)(pop)
; 5: duplicate acknowledgement cannot succeed immediately.
(push)(assert ack)(assert afterActive)(check-sat)(pop)
; 6: after reuse, old receipt still cannot match.
(push)(assert ack)(assert (= receiptGen afterGen))(check-sat)(pop)
; 7: exhausted generation cannot be reused.
(push)(assert (= generation maxGen))(assert reserve)(check-sat)(pop)
; 8: denied acknowledgement preserves charge, state and generation.
(push)(assert (not ack))(assert (or (distinct afterCharge charge) (distinct afterGen generation) (distinct afterActive active)))(check-sat)(pop)
; 9: admitted reservation cannot exceed cap.
(push)(assert reserve)(assert (> (+ peer request) cap))(check-sat)(pop)
; 10: successful acknowledgement refunds exactly this slot, not peer.
(push)(assert ack)(assert (distinct (+ peer afterCharge) peer))(check-sat)(pop)
; Positive controls: last generation can retire, zero-byte reserve and stale denial.
(push)(assert ack)(assert (= afterGen maxGen))(check-sat)(pop)
(push)(assert reserve)(assert (= request 0))(check-sat)(pop)
(push)(assert active)(assert (< receiptGen generation))(assert (not ack))(check-sat)(pop)
