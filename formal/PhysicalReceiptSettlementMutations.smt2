; Complement to PhysicalReceiptSettlement: identity and charge authentication,
; slot generation, and exactly-once refund under one serialized ledger.
; Not a runtime memory model proof. A receipt never outlives its ledger.
(set-logic QF_BV)
(declare-const owner (_ BitVec 64))
(declare-const target (_ BitVec 64))
(declare-const generation (_ BitVec 64))
(declare-const presented (_ BitVec 64))
(declare-const bytes (_ BitVec 64))
(declare-const charge (_ BitVec 64))
(declare-const used (_ BitVec 64))
(define-fun zero () (_ BitVec 64) #x0000000000000000)
(define-fun one () (_ BitVec 64) #x0000000000000001)
(define-fun maxgen () (_ BitVec 64) #xffffffffffffffff)
(assert (distinct owner zero))
(assert (distinct target zero))
(assert (bvule charge used))
(assert (=> (distinct charge zero) (bvult generation maxgen)))
(define-fun admit () Bool (and (= owner target) (= generation presented) (= charge bytes) (distinct charge zero)))
(define-fun nextUsed () (_ BitVec 64) (ite admit (bvsub used charge) used))
(define-fun nextGen () (_ BitVec 64) (ite admit (bvadd generation one) generation))
(define-fun nextCharge () (_ BitVec 64) (ite admit zero charge))
(define-fun secondAdmit () Bool (and (= owner target) (= nextGen presented) (= nextCharge bytes) (distinct nextCharge zero)))
; Each authentication component is necessary.
(push)(assert (distinct owner target))(assert admit)(check-sat)(pop)
(push)(assert (distinct generation presented))(assert admit)(check-sat)(pop)
(push)(assert (distinct charge bytes))(assert admit)(check-sat)(pop)
(push)(assert (= charge zero))(assert admit)(check-sat)(pop)
; Exact refund, generation advance and zero charge.
(push)(assert admit)(assert (distinct (bvadd nextUsed charge) used))(check-sat)(pop)
(push)(assert admit)(assert (not (bvult generation nextGen)))(check-sat)(pop)
(push)(assert admit)(assert (distinct nextCharge zero))(check-sat)(pop)
; A second acknowledgement using the post-ack state is denied.
(push)(assert admit)(assert secondAdmit)(check-sat)(pop)
; Foreign denied and last active generation settlement reachable.
(push)(assert (distinct owner target))(assert (not admit))(check-sat)(pop)
(push)(assert admit)(assert (= nextGen maxgen))(check-sat)(pop)
