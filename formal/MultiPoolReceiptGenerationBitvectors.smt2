; Fixed arbitrary slot projection of the concrete mutex ledger generation fence.
; 64-bit unsigned generation, MAX permanently exhausted. A fixed old receipt
; remains stale after successful reclaim; unrelated slot operations stutter.
; Assumes ledger object lifetime and immutable receipt identity, not C++ memory ordering.
(set-logic QF_BV)
(define-fun maxgen () (_ BitVec 64) #xffffffffffffffff)
(define-fun valid ((g (_ BitVec 64)) (a Bool)) Bool
 (and (distinct g (_ bv0 64)) (=> a (distinct g maxgen))))
(define-fun reserve-ok ((g (_ BitVec 64)) (a Bool)) Bool
 (and (not a) (distinct g maxgen)))
(define-fun ack-ok ((g (_ BitVec 64)) (a Bool) (token (_ BitVec 64)) (owner Bool)) Bool
 (and a owner (= token g)))
(define-fun nextgen ((g (_ BitVec 64))) (_ BitVec 64) (bvadd g (_ bv1 64)))
(declare-const g (_ BitVec 64))
(declare-const a Bool)
(declare-const old (_ BitVec 64))
(declare-const owner Bool)
(assert (valid g a))
; 10 proof obligations.
(push)(assert (not (valid (_ bv1 64) false)))(check-sat)(pop)
(push)(assert (reserve-ok g a))(assert (not (valid g true)))(check-sat)(pop)
(push)(assert (ack-ok g a old owner))(assert (not (valid (nextgen g) false)))(check-sat)(pop)
(push)(assert (ack-ok g a old owner))(assert (not (bvugt (nextgen g) g)))(check-sat)(pop)
(push)(assert (ack-ok g a old owner))(assert (not (bvult old (nextgen g))))(check-sat)(pop)
(push)(assert (bvult old g))(assert (ack-ok g a old owner))(check-sat)(pop)
(push)(assert (bvult old g))(assert (reserve-ok g a))(assert (ack-ok g true old owner))(check-sat)(pop)
(push)(assert (bvult old g))(assert a)(assert (not (bvult old (nextgen g))))(check-sat)(pop)
(push)(assert (= g maxgen))(assert (or (reserve-ok g a) (ack-ok g a old owner)))(check-sat)(pop)
(push)(assert (not owner))(assert (ack-ok g a old owner))(check-sat)(pop)
; 6 reachable/local boundary and negative controls.
(push)(assert (= g (_ bv1 64)))(assert (reserve-ok g a))(check-sat)(pop)
(push)(assert (= g #xfffffffffffffffe))(assert (ack-ok g a old owner))(assert (= (nextgen g) maxgen))(check-sat)(pop)
(push)(assert (= g maxgen))(assert (not (reserve-ok g a)))(check-sat)(pop)
; Mutant: no generation check would accept an older receipt.
(push)(assert (= g (_ bv2 64)))(assert (= old (_ bv1 64)))(assert a)(assert owner)(assert (not (ack-ok g a old owner)))(check-sat)(pop)
; Mutant: reserve at MAX would create invalid active slot, next increment wraps.
(push)(assert (= g maxgen))(assert (not a))(assert (not (valid g true)))(assert (= (nextgen g) (_ bv0 64)))(check-sat)(pop)
; Mutant: omit ledger owner check.
(push)(assert (= g (_ bv1 64)))(assert (= old g))(assert a)(assert (not owner))(assert (not (ack-ok g a old owner)))(check-sat)(pop)
