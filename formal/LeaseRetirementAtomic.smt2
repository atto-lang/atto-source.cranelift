; Atomic serialized transitions, not a proof of an OS or a mutex implementation.
(set-logic QF_BV)
(declare-const epoch (_ BitVec 64))
(declare-const receipt (_ BitVec 64))
(declare-const phase (_ BitVec 2))
(declare-const used (_ BitVec 8))
(declare-const same-broker Bool)
(declare-const quiescent Bool)
(declare-const busy1 Bool)
(declare-const busy2 Bool)
(assert (bvule phase #b10))
(assert (bvule used #x04))
(assert (=> (distinct phase #b00) (distinct used #x00)))
(define-fun valid ((p (_ BitVec 2)) (e (_ BitVec 64)) (u (_ BitVec 8)) (busy Bool)) Bool
 (and (not busy) same-broker quiescent (distinct p #b00) (= receipt e) (distinct u #x00)))
(define-fun r1 () Bool (valid phase epoch used busy1))
(define-fun p1 () (_ BitVec 2) (ite r1 #b00 phase))
(define-fun u1 () (_ BitVec 8) (ite r1 (bvsub used #x01) used))
(define-fun r2 () Bool (valid p1 epoch u1 busy2))
(define-fun u2 () (_ BitVec 8) (ite r2 (bvsub u1 #x01) u1))
; At most one successful retirement of identical lease.
(push)(assert (and r1 r2))(check-sat)(pop)
; No double credit release.
(push)(assert (bvugt (bvsub used u2) #x01))(check-sat)(pop)
; Denial or contention has no effect.
(push)(assert (and (not r1) (or (distinct p1 phase) (distinct u1 used))))(check-sat)(pop)
; Foreign identity cannot release even matching epoch.
(push)(assert (and (not same-broker) r1))(check-sat)(pop)
; Reacquire at the next generation cannot accept old receipt.
(push)(assert (and r1 (distinct epoch #xffffffffffffffff) (valid #b01 (bvadd epoch (_ bv1 64)) used busy2)))(check-sat)(pop)
; Generation exhaustion rejects acquisition instead of wrapping.
(define-fun can-acquire () Bool (and (= phase #b00) (distinct epoch #xffffffffffffffff)))
(push)(assert (and can-acquire (= (bvadd epoch (_ bv1 64)) (_ bv0 64))))(check-sat)(pop)
; Negative control: two independently validated snapshots can both debit.
(push)(assert (and r1 (valid phase epoch used busy2) (bvuge used #x02)))(check-sat)(pop)
; Negative control: ignoring broker identity would accept foreign receipt.
(push)(assert (and (not same-broker) (not busy1) quiescent (distinct phase #b00) (= receipt epoch) (distinct used #x00)))(check-sat)(pop)
; Negative control: after wrap and a second acquisition, an old epoch 1 can recur.
(push)(assert (and (= epoch #xffffffffffffffff) (= receipt (_ bv1 64)) (= receipt (bvadd (bvadd epoch (_ bv1 64)) (_ bv1 64)))))(check-sat)(pop)
