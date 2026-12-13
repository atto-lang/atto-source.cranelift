; Abstract Q31 chunk merge. Counts and limb arithmetic modeled as mathematical integers.
; Requires canonical exact partial accumulators; no runtime implementation/refinement claim.
(set-logic QF_LIA)
(define-fun B () Int 2147483648)
(define-fun M () Int 9223372036854775807)
(define-fun L () Int (- 9223372036854775808))
(define-fun total ((h Int) (r Int)) Int (+ (* h B) r))
(define-fun valid ((n Int) (h Int) (r Int)) Bool
 (and (<= 0 n) (<= n 65536) (<= 0 r) (< r B)
      (<= (* (- 2147483647) n B) (total h r))
      (<= (total h r) (* n B B))))
(define-fun carry ((r Int) (s Int)) Int (ite (>= (+ r s) B) 1 0))
(define-fun mh ((h Int) (r Int) (k Int) (s Int)) Int (+ h k (carry r s)))
(define-fun mr ((r Int) (s Int)) Int (- (+ r s) (* B (carry r s))))
(define-fun i64 ((x Int)) Bool (and (<= L x) (<= x M)))
(define-fun trunc ((x Int)) Int (ite (< x 0) (- (div (- x) B)) (div x B)))
(define-fun clip ((x Int)) Int (ite (< x (- B)) (- B) (ite (>= x B) (- B 1) x)))
(declare-const n Int)(declare-const h Int)(declare-const r Int)
(declare-const m Int)(declare-const k Int)(declare-const s Int)
(declare-const p Int)(declare-const j Int)(declare-const t Int)
(assert (and (valid n h r) (valid m k s) (valid p j t) (<= (+ n m p) 65536)))
; 1 nonvacuity
(check-sat)
; 2 exact sum
(push)(assert (distinct (total (mh h r k s) (mr r s)) (+ (total h r) (total k s))))(check-sat)(pop)
; 3 closure
(push)(assert (not (valid (+ n m) (mh h r k s) (mr r s))))(check-sat)(pop)
; 4 all arithmetic intermediates safe in signed 64-bit
(push)(assert (not (and (i64 h) (i64 k) (i64 r) (i64 s) (i64 (+ n m)) (i64 (+ h k)) (i64 (+ r s)) (i64 (* B (carry r s))) (i64 (mh h r k s)) (i64 (mr r s)))))(check-sat)(pop)
; 5 commutative limbs
(push)(assert (or (distinct (mh h r k s) (mh k s h r)) (distinct (mr r s) (mr s r))))(check-sat)(pop)
; 6 associative limbs, within count bound
(push)(assert (or (distinct (mh (mh h r k s) (mr r s) j t) (mh h r (mh k s j t) (mr s t))) (distinct (mr (mr r s) t) (mr r (mr s t)))))(check-sat)(pop)
; 7 zero identity
(push)(assert (or (distinct (mh h r 0 0) h) (distinct (mr r 0) r)))(check-sat)(pop)
; 8 zero count implies zero limbs
(push)(assert (= n 0))(assert (or (distinct h 0) (distinct r 0)))(check-sat)(pop)
; 9 finish after merge equals finish of mathematical sum
(push)(assert (distinct (clip (ite (and (< (mh h r k s) 0) (> (mr r s) 0)) (+ (mh h r k s) 1) (mh h r k s))) (clip (trunc (+ (total h r) (total k s))))))(check-sat)(pop)
; 10-13 witnesses for omitted high carry, low normalization, prematurely rounded partials, early saturation
(push)(assert (distinct (total (+ h k) (mr r s)) (+ (total h r) (total k s))))(check-sat)(pop)
(push)(assert (not (valid (+ n m) (mh h r k s) (+ r s))))(check-sat)(pop)
(push)(assert (distinct (clip (+ (trunc (total h r)) (trunc (total k s)))) (clip (trunc (+ (total h r) (total k s))))))(check-sat)(pop)
(push)(assert (distinct (clip (+ (clip (trunc (total h r))) (clip (trunc (total k s))))) (clip (trunc (+ (total h r) (total k s))))))(check-sat)(pop)
