; Mathematical host-reference admission model. No C/compiler refinement claim.
(set-logic QF_LIA)
(define-fun B () Int 2147483648)
(define-fun M () Int 65536)
(define-fun i64 ((x Int)) Bool (and (<= (- 9223372036854775808) x) (<= x 9223372036854775807)))
(define-fun bounds ((n Int) (r Int)) Bool (and (<= 0 n) (<= n M) (<= 0 r) (< r B)))
(define-fun limb-valid ((h Int) (r Int) (n Int)) Bool
 (and (bounds n r) (<= (* (- 2147483647) n) h) (<= h (* B n)) (or (< h (* B n)) (= r 0))))
(define-fun total ((h Int) (r Int)) Int (+ (* B h) r))
(define-fun oracle-valid ((h Int) (r Int) (n Int)) Bool
 (and (bounds n r) (<= (* (- 4611686016279904256) n) (total h r)) (<= (total h r) (* 4611686018427387904 n))))
(declare-const h Int)(declare-const r Int)(declare-const n Int)
(declare-const k Int)(declare-const s Int)(declare-const m Int)
(declare-const oh Int)(declare-const orr Int)(declare-const on Int)
(assert (and (i64 h) (i64 r) (i64 n) (i64 k) (i64 s) (i64 m) (i64 oh) (i64 orr) (i64 on)))
(define-fun admit () Bool (and (limb-valid h r n) (limb-valid k s m) (<= n (- M m))))
(define-fun oracle-admit () Bool (and (oracle-valid h r n) (oracle-valid k s m) (<= (+ n m) M)))
(define-fun carry () Int (ite (>= (+ r s) B) 1 0))
(define-fun nh () Int (+ h k carry))
(define-fun nr () Int (- (+ r s) (* B carry)))
(define-fun nn () Int (+ n m))
(define-fun out-h () Int (ite admit nh oh))
(define-fun out-r () Int (ite admit nr orr))
(define-fun out-n () Int (ite admit nn on))
; Nonvacuity: success and rejection both feasible.
(push)(assert admit)(check-sat)(pop)
(push)(assert (not admit))(check-sat)(pop)
; Equivalence for arbitrary signed input limbs and counts.
(push)(assert (distinct (limb-valid h r n) (oracle-valid h r n)))(check-sat)(pop)
(push)(assert (distinct admit oracle-admit))(check-sat)(pop)
; Denial preserves any initial output (model transition, not a memory proof).
(push)(assert (not admit))(assert (or (distinct out-h oh) (distinct out-r orr) (distinct out-n on)))(check-sat)(pop)
; Accepted merge is closed and arithmetic intermediates fit i64.
(push)(assert admit)(assert (not (and (oracle-valid nh nr nn) (i64 (+ h k)) (i64 (+ r s)) (i64 (- M m)) (i64 nh) (i64 nr) (i64 nn))))(check-sat)(pop)
(push)(assert admit)(assert (distinct (total nh nr) (+ (total h r) (total k s))))(check-sat)(pop)
; Negative controls: missing left, right, count, or top-residue guards.
(push)(assert (and (limb-valid k s m) (<= n (- M m)) (not admit)))(check-sat)(pop)
(push)(assert (and (limb-valid h r n) (<= n (- M m)) (not admit)))(check-sat)(pop)
(push)(assert (and (limb-valid h r n) (limb-valid k s m) (not admit)))(check-sat)(pop)
(push)(assert (and (bounds n r) (= h (* B n)) (> r 0) (not (oracle-valid h r n))))(check-sat)(pop)
