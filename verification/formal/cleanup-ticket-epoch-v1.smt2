; Abstract single-owner transition: ticket and epoch are never reused.
; Atomic transitions and trusted ticket identity assumed, not implementation proof.
(set-logic QF_BV)
(declare-const epoch (_ BitVec 64))
(declare-const issued (_ BitVec 64))
(declare-const rem (_ BitVec 64))
(declare-const active Bool)
(declare-const retired Bool)
(declare-const callback_epoch (_ BitVec 64))
(declare-const callback_ticket (_ BitVec 64))
(declare-const op (_ BitVec 2))
(define-fun max64 () (_ BitVec 64) #xffffffffffffffff)
(define-fun inv () Bool (and (=> active (and (not retired) (distinct issued (_ bv0 64)) (distinct rem (_ bv0 64)))) (=> retired (and (not active) (= rem (_ bv0 64))))))
(define-fun admit () Bool (and (= op #b00) (not retired) (not active) (distinct rem (_ bv0 64)) (distinct issued max64)))
(define-fun settle () Bool (and (= op #b01) (not retired) active (= callback_epoch epoch) (= callback_ticket issued)))
; Retirement is only permitted with no outstanding callback and no pending work.
(define-fun retire () Bool (and (= op #b10) (not retired) (not active) (= rem (_ bv0 64))))
; New generation is only permitted after retirement and without epoch wrap.
(define-fun restart () Bool (and (= op #b11) retired (distinct epoch max64)))
(define-fun epoch2 () (_ BitVec 64) (ite restart (bvadd epoch (_ bv1 64)) epoch))
(define-fun issued2 () (_ BitVec 64) (ite restart (_ bv0 64) (ite admit (bvadd issued (_ bv1 64)) issued)))
(define-fun rem2 () (_ BitVec 64) (ite settle (bvsub rem (_ bv1 64)) rem))
(define-fun active2 () Bool (or admit (and active (not settle))))
(define-fun retired2 () Bool (or retire (and retired (not restart))))
(assert inv)
; Invariant preserved for every operation.
(push)(assert (not (and (=> active2 (and (not retired2) (distinct issued2 (_ bv0 64)) (distinct rem2 (_ bv0 64)))) (=> retired2 (and (not active2) (= rem2 (_ bv0 64)))))))(check-sat)(pop)
; Stale epoch or ticket cannot settle or alter state.
(push)(assert (= op #b01))(assert (or (distinct callback_epoch epoch) (distinct callback_ticket issued)))(assert (or (distinct rem2 rem) (distinct active2 active) (distinct issued2 issued)))(check-sat)(pop)
; Duplicate settlement is rejected immediately, and the next admitted ticket differs.
(push)(assert settle)(assert (or active2 (and (distinct issued2 max64) (= callback_ticket (bvadd issued2 (_ bv1 64))))))(check-sat)(pop)
; No retirement with active callback or nonempty inventory.
(push)(assert retire)(assert (or active (distinct rem (_ bv0 64))))(check-sat)(pop)
; No wrap on either generation or admission ticket.
(push)(assert (or (and admit (not (bvugt issued2 issued))) (and restart (not (bvugt epoch2 epoch)))))(check-sat)(pop)
; Old-generation callback cannot match the immediate restart generation.
(push)(assert restart)(assert (= callback_epoch epoch))(assert (= callback_epoch epoch2))(check-sat)(pop)
; Settlement decrements exactly one remaining item, without unsigned underflow.
(push)(assert settle)(assert (not (bvult rem2 rem)))(check-sat)(pop)
; Negative controls: remove epoch comparison, remove ticket comparison, allow wrap.
(push)(assert active)(assert (= op #b01))(assert (= callback_ticket issued))(assert (distinct callback_epoch epoch))(assert (not settle))(check-sat)(pop)
(push)(assert active)(assert (= op #b01))(assert (= callback_epoch epoch))(assert (distinct callback_ticket issued))(assert (not settle))(check-sat)(pop)
(push)(assert retired)(assert (= epoch max64))(assert (= (bvadd epoch (_ bv1 64)) (_ bv0 64)))(assert (not restart))(check-sat)(pop)
; Nonvacuity: every transition is reachable in an invariant state.
(push)(assert admit)(check-sat)(pop)
(push)(assert settle)(check-sat)(pop)
(push)(assert retire)(check-sat)(pop)
(push)(assert restart)(check-sat)(pop)
