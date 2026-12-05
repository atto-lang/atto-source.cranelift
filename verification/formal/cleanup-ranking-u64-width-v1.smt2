(set-logic QF_BV)
(declare-const n (_ BitVec 64))
(declare-const r (_ BitVec 64))
(declare-const active Bool)
(define-fun cap () (_ BitVec 64) #x7fffffffffffffff)
(define-fun rank ((x (_ BitVec 64)) (a Bool)) (_ BitVec 64)
  (bvadd (bvshl x (_ bv1 64)) (ite a (_ bv0 64) (_ bv1 64))))
(define-fun wide ((x (_ BitVec 64)) (a Bool)) (_ BitVec 65)
  (bvadd (bvshl ((_ zero_extend 1) x) (_ bv1 65)) (ite a (_ bv0 65) (_ bv1 65))))
; safe representation for bounded inventories
(push)(assert (bvule r n))(assert (bvule n cap))(assert (distinct ((_ zero_extend 1) (rank r active)) (wide r active)))(check-sat)(pop)
; positive pending rank
(push)(assert (bvule r cap))(assert (=> active (distinct r (_ bv0 64))))(assert (= (rank r active) (_ bv0 64)))(check-sat)(pop)
; admission strictly decreases in unsigned ordering
(push)(assert (bvule r cap))(assert (distinct r (_ bv0 64)))(assert (not (bvult (rank r true) (rank r false))))(check-sat)(pop)
; settlement strictly decreases in unsigned ordering
(push)(assert (bvule r cap))(assert (distinct r (_ bv0 64)))(assert (not (bvult (rank (bvsub r (_ bv1 64)) false) (rank r true))))(check-sat)(pop)
; publication from pending empty has rank one
(push)(assert (distinct (rank (_ bv0 64) false) (_ bv1 64)))(check-sat)(pop)
; controls: without cap, pending rank wraps to zero
(push)(assert (bvugt r cap))(assert (= (rank r true) (_ bv0 64)))(check-sat)(pop)
; without cap, settlement can increase rank
(push)(assert (bvugt r cap))(assert (bvugt (rank (bvsub r (_ bv1 64)) false) (rank r true)))(check-sat)(pop)
; signed ordering fails even with unsigned safe cap
(push)(assert (bvule r cap))(assert (distinct r (_ bv0 64)))(assert (not (bvslt (rank (bvsub r (_ bv1 64)) false) (rank r true))))(check-sat)(pop)
