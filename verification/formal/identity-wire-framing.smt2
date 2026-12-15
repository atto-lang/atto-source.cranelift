; Wire-level lemmas for declaration identity v1. No resolver/cache authority.
; Full u32 bit-vector domain for prefixes; capacity invariant for append.
(set-logic QF_BV)
(declare-const x (_ BitVec 32))
(declare-const y (_ BitVec 32))
(declare-const used (_ BitVec 32))
(declare-const amount (_ BitVec 32))
(define-fun cap () (_ BitVec 32) #x00010000)
(define-fun b0 ((v (_ BitVec 32))) (_ BitVec 8) ((_ extract 31 24) v))
(define-fun b1 ((v (_ BitVec 32))) (_ BitVec 8) ((_ extract 23 16) v))
(define-fun b2 ((v (_ BitVec 32))) (_ BitVec 8) ((_ extract 15 8) v))
(define-fun b3 ((v (_ BitVec 32))) (_ BitVec 8) ((_ extract 7 0) v))
(define-fun be ((v (_ BitVec 32))) (_ BitVec 32)
 (concat (b0 v) (b1 v) (b2 v) (b3 v)))
(define-fun decode ((a (_ BitVec 8)) (b (_ BitVec 8)) (c (_ BitVec 8)) (d (_ BitVec 8))) (_ BitVec 32)
 (bvor (bvshl ((_ zero_extend 24) a) #x00000018)
       (bvshl ((_ zero_extend 24) b) #x00000010)
       (bvshl ((_ zero_extend 24) c) #x00000008)
       ((_ zero_extend 24) d)))
(define-fun wide-sum () (_ BitVec 33)
 (bvadd ((_ zero_extend 1) used) ((_ zero_extend 1) amount)))
(define-fun admitted () Bool (and (bvule used cap) (bvule amount (bvsub cap used))))
; 1: big-endian decoding reconstructs every possible u32.
(push)(assert (distinct (decode (b0 x) (b1 x) (b2 x) (b3 x)) x))(check-sat)(pop)
; 2: distinct prefixes cannot collide.
(push)(assert (distinct x y))(assert (= (be x) (be y)))(check-sat)(pop)
; 3: admitted addition neither wraps nor exceeds capacity.
(push)(assert admitted)(assert (or (bvult (bvadd used amount) used) (bvugt (bvadd used amount) cap)))(check-sat)(pop)
; 4: admission iff mathematical (33-bit) total fits the bound.
(push)(assert (distinct admitted (bvule wide-sum ((_ zero_extend 1) cap))))(check-sat)(pop)
; 5: four-byte prefix plus a valid field of at most 4096 bytes fits 4100.
(push)(assert (bvule x #x00001000))(assert (or (bvult (bvadd x #x00000004) x) (bvugt (bvadd x #x00000004) #x00001004)))(check-sat)(pop)
; 6: full capacity is reachable, not excluded by the safety assertions.
(push)(assert admitted)(assert (= used #x0000ffff))(assert (= amount #x00000001))(check-sat)(pop)
; 7: dropping the high 16 bits aliases the valid total-length boundary.
(push)(assert (= x #x00000000))(assert (= y cap))(assert (= ((_ extract 15 0) x) ((_ extract 15 0) y)))(check-sat)(pop)
; 8: using only wrapped addition falsely admits an over-capacity append.
(push)(assert (bvule used cap))(assert (bvule (bvadd used amount) cap))(assert (not admitted))(check-sat)(pop)
; 9: reversed-byte decoding does not preserve all valid field lengths.
(push)(assert (= x #x00000001))(assert (distinct (decode (b3 x) (b2 x) (b1 x) (b0 x)) x))(check-sat)(pop)
