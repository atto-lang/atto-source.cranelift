; Signed i64 representability of an exact 128-bit product; abstract bit-vector
; lemma, not a proof of the multiplication lowering or compiler implementation.
(set-logic QF_BV)
(declare-const p (_ BitVec 128))
(define-fun low () (_ BitVec 64) ((_ extract 63 0) p))
(define-fun high () (_ BitVec 64) ((_ extract 127 64) p))
(define-fun min64 () (_ BitVec 128) #xffffffffffffffff8000000000000000)
(define-fun max64 () (_ BitVec 128) #x00000000000000007fffffffffffffff)
(define-fun fits () Bool (and (bvsle min64 p) (bvsle p max64)))
(define-fun roundtrip () Bool (= p ((_ sign_extend 64) low)))
(define-fun sign-high () Bool (= high (ite (= ((_ extract 63 63) low) #b1) #xffffffffffffffff #x0000000000000000)))
; Fits iff the widened result round-trips through the destination width.
(push)(assert (distinct fits roundtrip))(check-sat)(pop)
; Independent limb predicate is equivalent to signed range admission.
(push)(assert (distinct fits sign-high))(check-sat)(pop)
; Both exact endpoints admitted; immediate neighbors rejected.
(push)(assert (or (not (and (bvsle min64 min64) (bvsle min64 max64))) (not (and (bvsle min64 max64) (bvsle max64 max64)))))(check-sat)(pop)
(push)(assert (= p (bvsub min64 (_ bv1 128))))(assert fits)(check-sat)(pop)
(push)(assert (= p (bvadd max64 (_ bv1 128))))(assert fits)(check-sat)(pop)
; Nonvacuity: accepted negative and positive products, rejected product.
(push)(assert fits)(assert (bvslt p (_ bv0 128)))(check-sat)(pop)
(push)(assert fits)(assert (bvsgt p (_ bv0 128)))(check-sat)(pop)
(push)(assert (not fits))(check-sat)(pop)
; Mutations: checking high==0 rejects valid negatives and admits overflowing positives.
(push)(assert fits)(assert (distinct high (_ bv0 64)))(check-sat)(pop)
(push)(assert (not fits))(assert (= high (_ bv0 64)))(check-sat)(pop)
