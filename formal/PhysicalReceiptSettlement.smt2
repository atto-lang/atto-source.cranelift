; Abstract immutable receipt identity and serialized ledger settlement.
; Ledger lifetime exceeds receipt lifetime; moves require external synchronization.
(set-logic QF_BV)
(declare-const owner (_ BitVec 64))
(declare-const target (_ BitVec 64))
(declare-const generation (_ BitVec 64))
(declare-const presented (_ BitVec 64))
(declare-const charge (_ BitVec 64))
(declare-const bytes (_ BitVec 64))
(declare-const used (_ BitVec 64))
(define-fun maxgen () (_ BitVec 64) #xffffffffffffffff)
(define-fun zero () (_ BitVec 64) #x0000000000000000)
(define-fun one () (_ BitVec 64) #x0000000000000001)
(assert (distinct owner zero))
(assert (distinct target zero))
(assert (bvule charge used))
(assert (=> (distinct charge zero) (bvult generation maxgen)))
(define-fun admit () Bool (and (= owner target) (= generation presented) (= charge bytes) (distinct charge zero)))
(define-fun nextCharge () (_ BitVec 64) (ite admit zero charge))
(define-fun nextUsed () (_ BitVec 64) (ite admit (bvsub used charge) used))
(define-fun nextGeneration () (_ BitVec 64) (ite admit (bvadd generation one) generation))
(define-fun secondAdmit () Bool (and (= owner target) (= nextGeneration presented) (= nextCharge bytes) (distinct nextCharge zero)))
; foreign, stale, duplicate and zero-charge acknowledgements deny.
(push)(assert (distinct owner target))(assert admit)(check-sat)(pop)
(push)(assert (distinct generation presented))(assert admit)(check-sat)(pop)
(push)(assert (= charge zero))(assert admit)(check-sat)(pop)
; denial is neutral.
(push)(assert (not admit))(assert (or (distinct nextCharge charge) (distinct nextUsed used) (distinct nextGeneration generation)))(check-sat)(pop)
; exact refund without underflow or generation wrap.
(push)(assert admit)(assert (or (bvugt nextUsed used) (distinct (bvadd nextUsed charge) used) (not (bvult generation nextGeneration))))(check-sat)(pop)
; a previously accepted receipt cannot acknowledge after identical-size reissue.
(push)(assert admit)(assert (= nextGeneration presented))(check-sat)(pop)
; A second acknowledgement with the same receipt is denied from the post-ack state.
(push)(assert admit)(assert secondAdmit)(check-sat)(pop)
; last active generation may retire to MAX.
(push)(assert admit)(assert (= nextGeneration maxgen))(check-sat)(pop)
; missing owner check admits foreign receipt.
(push)(assert (distinct owner target))(assert (= generation presented))(assert (= charge bytes))(assert (distinct charge zero))(check-sat)(pop)
; missing generation check admits stale receipt with identical bytes.
(push)(assert (= owner target))(assert (distinct generation presented))(assert (= charge bytes))(assert (distinct charge zero))(check-sat)(pop)
