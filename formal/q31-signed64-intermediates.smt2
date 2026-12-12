; Signed-64 intermediate safety for the Q31 host reference, overapproximated
; admissible limb bounds. Not a proof of C memory or compiler refinement.
(set-logic QF_BV)
(declare-const h (_ BitVec 64))
(declare-const k (_ BitVec 64))
(declare-const r (_ BitVec 64))
(declare-const s (_ BitVec 64))
(declare-const n (_ BitVec 64))
(declare-const m (_ BitVec 64))
(define-fun B () (_ BitVec 64) (_ bv2147483648 64))
(define-fun H () (_ BitVec 64) (_ bv140737488355328 64))
(define-fun M () (_ BitVec 64) (_ bv65536 64))
(define-fun hi-ok ((x (_ BitVec 64))) Bool (and (bvsle (bvneg H) x) (bvsle x H)))
(define-fun lo-ok ((x (_ BitVec 64))) Bool (and (bvsle (_ bv0 64) x) (bvslt x B)))
(define-fun count-ok ((x (_ BitVec 64))) Bool (and (bvsle (_ bv0 64) x) (bvsle x M)))
(define-fun w ((x (_ BitVec 64))) (_ BitVec 128) ((_ sign_extend 64) x))
(define-fun low () (_ BitVec 64) (bvadd r s))
(define-fun carry () (_ BitVec 64) (ite (bvsge low B) (_ bv1 64) (_ bv0 64)))
(define-fun out-r () (_ BitVec 64) (bvsub low (bvmul B carry)))
(define-fun out-h () (_ BitVec 64) (bvadd (bvadd h k) carry))
(define-fun out-n () (_ BitVec 64) (bvadd n m))
(define-fun admissible () Bool (and (hi-ok h) (hi-ok k) (lo-ok r) (lo-ok s) (count-ok n) (count-ok m) (bvsle n (bvsub M m))))
; Nonvacuity.
(push)(assert admissible)(check-sat)(pop)
; Both low limb and high limb additions, including carry, cannot wrap.
(push)(assert admissible)(assert (distinct (w low) (bvadd (w r) (w s))))(check-sat)(pop)
(push)(assert admissible)(assert (or (distinct (w (bvadd h k)) (bvadd (w h) (w k))) (distinct (w out-h) (bvadd (bvadd (w h) (w k)) (w carry)))))(check-sat)(pop)
; Low normalization is exact, canonical, and count cannot wrap.
(push)(assert admissible)(assert (not (and (lo-ok out-r) (= (w out-r) (bvsub (bvadd (w r) (w s)) (bvmul (w B) (w carry)))))))(check-sat)(pop)
(push)(assert admissible)(assert (not (and (count-ok out-n) (= (w out-n) (bvadd (w n) (w m))))))(check-sat)(pop)
; Missing high-bound checks permit signed wrap; missing normalization permits a noncanonical low limb.
(push)(assert (= h (_ bv9223372036854775807 64)))(assert (= k (_ bv1 64)))(assert (distinct (w (bvadd h k)) (bvadd (w h) (w k))))(check-sat)(pop)
(push)(assert admissible)(assert (not (lo-ok low)))(check-sat)(pop)
; Missing combined count check admits an oversized count.
(push)(assert (count-ok n))(assert (count-ok m))(assert (not (count-ok out-n)))(check-sat)(pop)
