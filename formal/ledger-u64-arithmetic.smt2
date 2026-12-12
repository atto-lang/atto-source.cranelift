; Per-pool projection of the mutex-serialized native ledger, arbitrary slot count.
; other is the mathematical aggregate of all unchanged entries in this pool.
; Authenticated receipt, stable owner lifetime and atomic operation assumed.
(set-logic QF_BV)
(declare-const cap (_ BitVec 64))
(declare-const used (_ BitVec 64))
(declare-const other (_ BitVec 64))
(declare-const charge (_ BitVec 64))
(declare-const request (_ BitVec 64))
(declare-const gen (_ BitVec 64))
(declare-const live Bool)
(declare-const present Bool)
(declare-const selected Bool)
(declare-const auth Bool)
(declare-const token (_ BitVec 64))
(declare-const op Bool) ; true reserve, false refund
(define-fun z () (_ BitVec 64) (_ bv0 64))
(define-fun one () (_ BitVec 64) (_ bv1 64))
(define-fun max () (_ BitVec 64) #xffffffffffffffff)
(define-fun wide ((x (_ BitVec 64))) (_ BitVec 65) ((_ zero_extend 1) x))
(define-fun amount () (_ BitVec 64) (ite present request z))
(assert (and (bvule used cap) (= (wide used) (bvadd (wide other) (wide charge)))
             (=> (not live) (= charge z)) (bvuge gen one) (=> live (bvult gen max))))
(define-fun admit () Bool (and op selected (not live) (bvult gen max) (bvule amount (bvsub cap used))))
(define-fun refund () Bool (and (not op) auth live (= token gen)))
(define-fun nu () (_ BitVec 64) (ite admit (bvadd used amount) (ite refund (bvsub used charge) used)))
(define-fun nc () (_ BitVec 64) (ite admit amount (ite refund z charge)))
(define-fun ng () (_ BitVec 64) (ite refund (bvadd gen one) gen))
(define-fun nl () Bool (ite admit true (ite refund false live)))
; 1: capacity preserved.
(push)(assert (bvugt nu cap))(check-sat)(pop)
; 2: admitted addition cannot wrap (65-bit mathematical sum).
(push)(assert admit)(assert (distinct (wide nu) (bvadd (wide used) (wide amount))))(check-sat)(pop)
; 3: refund cannot underflow (65-bit mathematical difference).
(push)(assert refund)(assert (distinct (wide nu) (bvsub (wide used) (wide charge))))(check-sat)(pop)
; 4: accounting equals unchanged aggregate plus new slot charge.
(push)(assert (distinct (wide nu) (bvadd (wide other) (wide nc))))(check-sat)(pop)
; 5: live slots cannot carry the retired generation, and gen never wraps to zero.
(push)(assert (or (= ng z) (and nl (= ng max))))(check-sat)(pop)
; 6: inactive slot retains no charge.
(push)(assert (and (not nl) (distinct nc z)))(check-sat)(pop)
; 7: retired generation is absorbing.
(push)(assert (= gen max))(assert (or admit refund (distinct ng gen) nl))(check-sat)(pop)
; 8: an absent pool request changes no accounting on admission.
(push)(assert admit)(assert (not present))(assert (or (distinct nu used) (distinct nc z)))(check-sat)(pop)
; 9: rejection preserves every projected field.
(push)(assert (not admit))(assert (not refund))(assert (or (distinct nu used) (distinct nc charge) (distinct ng gen) (distinct nl live)))(check-sat)(pop)
; witnesses: exact full-width allocation, final refund, absent pool, zero byte admission.
(push)(assert admit)(assert (= amount max))(assert (= nu max))(check-sat)(pop)
(push)(assert refund)(assert (= gen (bvsub max one)))(assert (= ng max))(check-sat)(pop)
(push)(assert admit)(assert (not present))(assert (= used cap))(check-sat)(pop)
(push)(assert admit)(assert present)(assert (= request z))(check-sat)(pop)
