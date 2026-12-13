; Reference packed 64-bit close/pin gate: one monotonic close bit and 63-bit count.
; CAS/RMW transitions are atomic. Release requires an independently authenticated
; unconsumed physical-return receipt. No reopening, C11 weak-memory or implementation proof.
(set-logic QF_BV)
(define-fun high () (_ BitVec 64) #x8000000000000000)
(define-fun cap () (_ BitVec 64) #x7fffffffffffffff)
(define-fun one () (_ BitVec 64) (_ bv1 64))
(define-fun zero () (_ BitVec 64) (_ bv0 64))
(define-fun closed ((w (_ BitVec 64))) Bool (distinct (bvand w high) zero))
(define-fun count ((w (_ BitVec 64))) (_ BitVec 64) (bvand w cap))
(declare-const word (_ BitVec 64))
(declare-const expected (_ BitVec 64))
(declare-const op (_ BitVec 3))
(declare-const authenticated Bool)
(declare-const reclaimed Bool)
(define-fun inv ((w (_ BitVec 64)) (r Bool)) Bool (=> r (= w high)))
(define-fun enter () Bool (and (= op #b000) (= expected word) (not (closed word)) (bvult (count word) cap) (not reclaimed)))
(define-fun close () Bool (and (= op #b001) (not (closed word))))
(define-fun leave () Bool (and (= op #b010) authenticated (distinct (count word) zero)))
(define-fun reclaim () Bool (and (= op #b011) (= word high) (not reclaimed)))
(define-fun next () (_ BitVec 64) (ite enter (bvadd word one) (ite close (bvor word high) (ite leave (bvsub word one) word))))
(define-fun reclaimed_next () Bool (or reclaimed reclaim))
; 1: initialization, 2: invariant preservation.
(push)(assert (not (inv zero false)))(check-sat)(pop)
(assert (inv word reclaimed))
(push)(assert (not (inv next reclaimed_next)))(check-sat)(pop)
; 3: no admission after close; 4: no stale CAS; 5: no increment overflow.
(push)(assert (closed word))(assert enter)(check-sat)(pop)
(push)(assert (distinct expected word))(assert enter)(check-sat)(pop)
(push)(assert enter)(assert (or (closed next) (not (bvugt (count next) (count word)))))(check-sat)(pop)
; 6: close preserves pin count; 7: release preserves close bit and decreases count.
(push)(assert close)(assert (distinct (count next) (count word)))(check-sat)(pop)
(push)(assert leave)(assert (or (distinct (closed next) (closed word)) (not (bvult (count next) (count word)))))(check-sat)(pop)
; 8: unauthenticated return cannot consume a pin; 9: reclaimed implies zero pins.
(push)(assert (= op #b010))(assert (not authenticated))(assert (distinct next word))(check-sat)(pop)
(push)(assert reclaimed_next)(assert (distinct (count next) zero))(check-sat)(pop)
; 10: closed never reopens under any accepted operation.
(push)(assert (closed word))(assert (not (closed next)))(check-sat)(pop)
; 11-14: nonvacuity of all four valid operations.
(push)(assert enter)(check-sat)(pop)
(push)(assert close)(check-sat)(pop)
(push)(assert leave)(assert (closed word))(check-sat)(pop)
(push)(assert reclaim)(check-sat)(pop)
; 15: split check-then-increment is unsafe. An earlier observation of open/zero,
; a concurrent close/reclaim, and a delayed unguarded increment can coexist.
(push)(assert (= expected zero))(assert (= word high))(assert reclaimed)(assert (distinct (count (bvadd word one)) zero))(check-sat)(pop)
