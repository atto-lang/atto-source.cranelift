; Two arbitrary distinct (ledger,slot) identities; atomic serialized receipt
; acknowledgement and reservation. IDs are immutable and globally unambiguous
; for the object lifetime. No pointer reuse, scheduler, or C++ memory-order claim.
(set-logic QF_BV)
(define-fun zero () (_ BitVec 64) (_ bv0 64))
(define-fun one () (_ BitVec 64) (_ bv1 64))
(define-fun maxgen () (_ BitVec 64) #xffffffffffffffff)
(define-fun valid ((g (_ BitVec 64)) (a Bool)) Bool
  (and (distinct g zero) (=> a (distinct g maxgen))))
(define-fun ack ((g (_ BitVec 64)) (a Bool) (l (_ BitVec 64)) (s (_ BitVec 64)) (tl (_ BitVec 64)) (ts (_ BitVec 64)) (tg (_ BitVec 64))) Bool
  (and a (= l tl) (= s ts) (= g tg)))
(define-fun next ((g (_ BitVec 64)) (ok Bool)) (_ BitVec 64)
  (ite ok (bvadd g one) g))
(define-fun active-after ((a Bool) (ok Bool)) Bool
  (and a (not ok)))
(define-fun reserve ((g (_ BitVec 64)) (a Bool)) Bool
  (and (not a) (distinct g maxgen)))
(declare-const l0 (_ BitVec 64))
(declare-const s0 (_ BitVec 64))
(declare-const g0 (_ BitVec 64))
(declare-const a0 Bool)
(declare-const l1 (_ BitVec 64))
(declare-const s1 (_ BitVec 64))
(declare-const g1 (_ BitVec 64))
(declare-const a1 Bool)
(declare-const tl (_ BitVec 64))
(declare-const ts (_ BitVec 64))
(declare-const tg (_ BitVec 64))
(define-fun ok0 () Bool (ack g0 a0 l0 s0 tl ts tg))
(define-fun ok1 () Bool (ack g1 a1 l1 s1 tl ts tg))
(define-fun n0 () (_ BitVec 64) (next g0 ok0))
(define-fun n1 () (_ BitVec 64) (next g1 ok1))
(define-fun b0 () Bool (active-after a0 ok0))
(define-fun b1 () Bool (active-after a1 ok1))
(assert (and (valid g0 a0) (valid g1 a1)
  (distinct l0 zero) (distinct l1 zero)
  (or (distinct l0 l1) (distinct s0 s1))))
; 1. A single receipt cannot settle two distinct slots.
(push)(assert (and ok0 ok1))(check-sat)(pop)
; 2. Foreign ledger, even if slot and generation coincide.
(push)(assert (distinct tl l0))(assert ok0)(check-sat)(pop)
; 3. Foreign slot, even if ledger and generation coincide.
(push)(assert (distinct ts s0))(assert ok0)(check-sat)(pop)
; 4. Stale generation cannot settle.
(push)(assert (distinct tg g0))(assert ok0)(check-sat)(pop)
; 5. Inactive receipt cannot settle.
(push)(assert (not a0))(assert ok0)(check-sat)(pop)
; 6. Product invariant preserved.
(push)(assert (not (and (valid n0 b0) (valid n1 b1))))(check-sat)(pop)
; 7. Successful acknowledgement strictly advances without wrap.
(push)(assert ok0)(assert (not (bvugt n0 g0)))(check-sat)(pop)
; 8. Denied acknowledgement stutters.
(push)(assert (not ok0))(assert (or (distinct n0 g0) (distinct b0 a0)))(check-sat)(pop)
; 9. Successful acknowledgement preserves the entire peer slot state.
(push)(assert ok0)(assert (or (distinct n1 g1) (distinct b1 a1)))(check-sat)(pop)
; 10. Old receipt remains stale even if this slot can immediately re-reserve.
(push)(assert ok0)(assert (reserve n0 b0))(assert (ack n0 true l0 s0 tl ts tg))(check-sat)(pop)
; 11. Exhausted generation cannot reserve.
(push)(assert (= g0 maxgen))(assert (reserve g0 a0))(check-sat)(pop)
; 12. Acknowledgement closes active state.
(push)(assert ok0)(assert b0)(check-sat)(pop)
; Six nonvacuity witnesses, including same-generation neighbors.
(push)(assert ok0)(assert a1)(assert (= g0 g1))(assert (= l0 l1))(assert (distinct s0 s1))(check-sat)(pop)
(push)(assert ok0)(assert a1)(assert (= g0 g1))(assert (= s0 s1))(assert (distinct l0 l1))(check-sat)(pop)
(push)(assert ok0)(assert (= g0 #xfffffffffffffffe))(assert (= n0 maxgen))(check-sat)(pop)
(push)(assert a0)(assert (= l0 tl))(assert (= s0 ts))(assert (bvult tg g0))(assert (not ok0))(check-sat)(pop)
(push)(assert (not a0))(assert (= l0 tl))(assert (= s0 ts))(assert (= g0 tg))(assert (not ok0))(check-sat)(pop)
(push)(assert ok0)(assert (reserve n0 b0))(assert (not (ack n0 true l0 s0 tl ts tg)))(check-sat)(pop)
