; Machine-width counterpart to PhysicalReceiptBoundedDiagnostics.smt2.
; Conditional on exactly-once error accounting; representation only.
; 7-bit kept, nonnegative signed-64 suppressed, 65-bit mathematical display sum.
(set-logic QF_BV)
(define-fun cap () (_ BitVec 7) (_ bv64 7))
(define-fun limit () (_ BitVec 64) #x7fffffffffffffff)
(define-fun valid ((k (_ BitVec 7)) (s (_ BitVec 64))) Bool
 (and (bvule k cap) (bvule s limit) (=> (bvult k cap) (= s (_ bv0 64)))))
(define-fun next-k ((k (_ BitVec 7))) (_ BitVec 7)
 (ite (bvult k cap) (bvadd k (_ bv1 7)) k))
(define-fun next-s ((k (_ BitVec 7)) (s (_ BitVec 64))) (_ BitVec 64)
 (ite (and (= k cap) (bvult s limit)) (bvadd s (_ bv1 64)) s))
(define-fun total ((k (_ BitVec 7)) (s (_ BitVec 64))) (_ BitVec 65)
 (bvadd ((_ zero_extend 58) k) ((_ zero_extend 1) s)))
(define-fun clean ((k (_ BitVec 7)) (s (_ BitVec 64))) Bool
 (and (= k (_ bv0 7)) (= s (_ bv0 64))))
(declare-const k (_ BitVec 7))
(declare-const s (_ BitVec 64))
(assert (valid k s))
; UNSAT: initialization, inductiveness, exact nonsaturated increment, saturation stutter,
; nonzero after failure, monotonicity, no signed overflow in either field,
; safe widened display sum, signed 64-bit total guard below maximum.
(push)(assert (not (valid (_ bv0 7) (_ bv0 64))))(check-sat)(pop)
(push)(assert (not (valid (next-k k) (next-s k s))))(check-sat)(pop)
(push)(assert (bvult s limit))(assert (distinct (total (next-k k) (next-s k s)) (bvadd (total k s) (_ bv1 65))))(check-sat)(pop)
(push)(assert (= s limit))(assert (or (distinct (next-k k) k) (distinct (next-s k s) s)))(check-sat)(pop)
(push)(assert (clean (next-k k) (next-s k s)))(check-sat)(pop)
(push)(assert (bvult (total (next-k k) (next-s k s)) (total k s)))(check-sat)(pop)
(push)(assert (bvslt (next-s k s) (_ bv0 64)))(check-sat)(pop)
(push)(assert (bvugt (next-k k) cap))(check-sat)(pop)
(push)(assert (bvugt (total k s) (_ bv9223372036854775871 65)))(check-sat)(pop)
(push)(assert (bvule (total k s) ((_ zero_extend 1) limit)))(assert (bvslt (bvadd ((_ zero_extend 57) k) s) (_ bv0 64)))(check-sat)(pop)
; SAT: boundary witnesses and deliberate faults.
(push)(assert (= k (_ bv63 7)))(assert (= (next-k k) cap))(assert (= (next-s k s) (_ bv0 64)))(check-sat)(pop)
(push)(assert (= k cap))(assert (= s (_ bv0 64)))(assert (= (next-s k s) (_ bv1 64)))(check-sat)(pop)
(push)(assert (= s limit))(assert (= (next-s k s) limit))(check-sat)(pop)
(push)(assert (= s limit))(assert (bvslt (bvadd s (_ bv1 64)) (_ bv0 64)))(check-sat)(pop)
(push)(assert (= s limit))(assert (bvslt (bvadd ((_ zero_extend 57) k) s) (_ bv0 64)))(check-sat)(pop)
(push)(assert (clean k s))(assert (distinct (total k s) (total (next-k k) (next-s k s))))(check-sat)(pop)
