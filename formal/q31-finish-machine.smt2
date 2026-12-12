; Q31 finish machine arithmetic over signed 64-bit limbs.
; Envelope contains every admitted count <= 65536; it intentionally also permits
; states not reachable from a valid accumulator. No compiler refinement claim.
(set-logic QF_BV)
(define-fun B () (_ BitVec 64) (_ bv2147483648 64))
(define-fun lo () (_ BitVec 64) (bvneg (_ bv2147483648 64)))
(define-fun hi () (_ BitVec 64) (_ bv2147483647 64))
(declare-const h (_ BitVec 64))
(declare-const r (_ BitVec 64))
(assert (bvsge h (bvneg (_ bv140737488355328 64))))
(assert (bvsle h (_ bv140737488355328 64)))
(assert (bvult r B))
(define-fun correction () (_ BitVec 64) (ite (and (bvslt h (_ bv0 64)) (distinct r (_ bv0 64))) (_ bv1 64) (_ bv0 64)))
(define-fun q () (_ BitVec 64) (bvadd h correction))
(define-fun x () (_ BitVec 96) (bvadd (bvshl ((_ sign_extend 32) h) (_ bv31 96)) ((_ zero_extend 32) r)))
(define-fun trunc96 () (_ BitVec 96) (ite (bvslt x (_ bv0 96)) (bvneg (bvlshr (bvneg x) (_ bv31 96))) (bvlshr x (_ bv31 96))))
(define-fun clamped () (_ BitVec 64) (ite (bvslt q lo) lo (ite (bvsgt q hi) hi q)))
(define-fun result () (_ BitVec 32) ((_ extract 31 0) clamped))
(define-fun spec () (_ BitVec 96) (ite (bvslt trunc96 ((_ sign_extend 32) lo)) ((_ sign_extend 32) lo) (ite (bvsgt trunc96 ((_ sign_extend 32) hi)) ((_ sign_extend 32) hi) trunc96)))
; 1. Signed correction cannot overflow machine width.
(push)(assert (distinct ((_ sign_extend 1) q) (bvadd ((_ sign_extend 1) h) ((_ zero_extend 1) correction))))(check-sat)(pop)
; 2. Machine quotient equals independent widened truncation.
(push)(assert (distinct ((_ sign_extend 32) q) trunc96))(check-sat)(pop)
; 3. Narrowing after clamp is lossless.
(push)(assert (distinct ((_ sign_extend 32) result) clamped))(check-sat)(pop)
; 4. Machine output equals independently widened saturated result.
(push)(assert (distinct ((_ sign_extend 64) result) spec))(check-sat)(pop)
; 5-7. Reachability and a floor-rounding mutant.
(push)(assert (bvsgt q hi))(check-sat)(pop)
(push)(assert (bvslt q lo))(check-sat)(pop)
(push)(assert (distinct ((_ sign_extend 32) h) trunc96))(check-sat)(pop)
