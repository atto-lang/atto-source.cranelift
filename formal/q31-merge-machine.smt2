; Q31 two-input merge, machine-width arithmetic under canonical admission.
; Model only: not C/Atto compiler refinement or concurrency proof.
(set-logic QF_BV)
(define-fun B () (_ BitVec 64) (_ bv2147483648 64))
(define-fun N () (_ BitVec 64) (_ bv65536 64))
(define-fun upper ((n (_ BitVec 64))) (_ BitVec 64) (bvshl n (_ bv31 64)))
(define-fun lower ((n (_ BitVec 64))) (_ BitVec 64) (bvsub n (upper n)))
(define-fun valid ((h (_ BitVec 64)) (r (_ BitVec 64)) (n (_ BitVec 64))) Bool
 (and (bvule n N) (bvult r B) (bvsge h (lower n)) (bvsle h (upper n)) (or (bvslt h (upper n)) (= r (_ bv0 64)))))
(declare-const ah (_ BitVec 64))(declare-const ar (_ BitVec 64))(declare-const an (_ BitVec 64))
(declare-const bh (_ BitVec 64))(declare-const br (_ BitVec 64))(declare-const bn (_ BitVec 64))
(assert (valid ah ar an))(assert (valid bh br bn))(assert (bvule an (bvsub N bn)))
(define-fun sumr () (_ BitVec 64) (bvadd ar br))
(define-fun carry () (_ BitVec 64) (ite (bvuge sumr B) (_ bv1 64) (_ bv0 64)))
(define-fun sumh () (_ BitVec 64) (bvadd ah bh))
(define-fun rh () (_ BitVec 64) (bvadd sumh carry))
(define-fun rr () (_ BitVec 64) (bvsub sumr (bvshl carry (_ bv31 64))))
(define-fun rn () (_ BitVec 64) (bvadd an bn))
(define-fun wide ((h (_ BitVec 64)) (r (_ BitVec 64))) (_ BitVec 96)
 (bvadd (bvshl ((_ sign_extend 32) h) (_ bv31 96)) ((_ zero_extend 32) r)))
; 1-3. Intermediate high, corrected high, low and count additions do not wrap.
(push)(assert (distinct ((_ sign_extend 1) sumh) (bvadd ((_ sign_extend 1) ah) ((_ sign_extend 1) bh))))(check-sat)(pop)
(push)(assert (distinct ((_ sign_extend 1) rh) (bvadd ((_ sign_extend 1) sumh) ((_ zero_extend 1) carry))))(check-sat)(pop)
(push)(assert (or (distinct ((_ zero_extend 1) sumr) (bvadd ((_ zero_extend 1) ar) ((_ zero_extend 1) br))) (distinct ((_ zero_extend 1) rn) (bvadd ((_ zero_extend 1) an) ((_ zero_extend 1) bn)))))(check-sat)(pop)
; 4-6. Canonical remainder, exact wide value, canonical output.
(push)(assert (not (bvult rr B)))(check-sat)(pop)
(push)(assert (distinct (wide rh rr) (bvadd (wide ah ar) (wide bh br))))(check-sat)(pop)
(push)(assert (not (valid rh rr rn)))(check-sat)(pop)
; 7-9. Carry reachable, no-carry reachable, dropped carry is observably wrong.
(push)(assert (= carry (_ bv1 64)))(check-sat)(pop)
(push)(assert (= carry (_ bv0 64)))(check-sat)(pop)
(push)(assert (distinct (wide sumh rr) (bvadd (wide ah ar) (wide bh br))))(check-sat)(pop)
