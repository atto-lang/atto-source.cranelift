; Atomic pair reservation/release on an arbitrary finite number of pools.
; Mathematical integer accounting with uint64 capacity bound. No ownership,
; concurrent implementation, allocation or liveness refinement is claimed.
(set-logic ALL)
(declare-const N Int)
(declare-const i Int)
(declare-const j Int)
(declare-const k Int)
(declare-const cap (Array Int Int))
(declare-const used (Array Int Int))
(declare-const x Int)
(declare-const y Int)
(declare-const op Int) ; 0 reserve, 1 release
(define-fun max64 () Int 18446744073709551615)
(define-fun valid ((p Int)) Bool (and (<= 0 p) (< p N)))
(define-fun bound ((p Int) (u (Array Int Int))) Bool
  (and (<= 0 (select u p)) (<= (select u p) (select cap p)) (<= (select cap p) max64)))
(assert (> N 0))
(assert (valid k))
(assert (=> (valid i) (bound i used)))
(assert (=> (valid j) (bound j used)))
(assert (bound k used))
(define-fun eligible () Bool (and (valid i) (valid j) (distinct i j) (>= x 0) (>= y 0)))
(define-fun reserve () Bool (and eligible (= op 0) (<= x (- (select cap i) (select used i))) (<= y (- (select cap j) (select used j)))))
(define-fun release () Bool (and eligible (= op 1) (<= x (select used i)) (<= y (select used j))))
(define-fun accepted () Bool (or reserve release))
(define-fun delta1 () Int (ite reserve x (- x)))
(define-fun delta2 () Int (ite reserve y (- y)))
(define-fun after () (Array Int Int)
  (ite accepted (store (store used i (+ (select used i) delta1)) j (+ (select used j) delta2)) used))
; 1 initialization with all-zero usage, assuming valid capacities.
(push)(assert (not (bound k ((as const (Array Int Int)) 0))))(check-sat)(pop)
; 2 pointwise invariant preserved, for arbitrary observer k.
(push)(assert (not (bound k after)))(check-sat)(pop)
; 3 whole-array denial stutters.
(push)(assert (not accepted))(assert (distinct after used))(check-sat)(pop)
; 4 unrelated pool unchanged.
(push)(assert (distinct k i))(assert (distinct k j))(assert (distinct (select after k) (select used k)))(check-sat)(pop)
; 5 reserve changes both selected pools by requested amounts.
(push)(assert reserve)(assert (or (distinct (select after i) (+ (select used i) x)) (distinct (select after j) (+ (select used j) y))))(check-sat)(pop)
; 6 release changes both selected pools by requested amounts.
(push)(assert release)(assert (or (distinct (select after i) (- (select used i) x)) (distinct (select after j) (- (select used j) y))))(check-sat)(pop)
; 7 second pool insufficient => no partial reservation.
(push)(assert eligible)(assert (= op 0))(assert (> y (- (select cap j) (select used j))))(assert (distinct after used))(check-sat)(pop)
; 8 second pool insufficient => no partial release.
(push)(assert eligible)(assert (= op 1))(assert (> y (select used j)))(assert (distinct after used))(check-sat)(pop)
; 9 alias rejected.
(push)(assert (= i j))(assert accepted)(check-sat)(pop)
; 10 accepted reservation sums fit uint64 individually.
(push)(assert reserve)(assert (or (> (+ (select used i) x) max64) (> (+ (select used j) y) max64)))(check-sat)(pop)
; Nonvacuity: both accepted at full capacity, release to zero, deny second, arbitrary scale.
(push)(assert reserve)(assert (> x 0))(assert (> y 0))(assert (= (select after i) max64))(assert (= (select after j) max64))(check-sat)(pop)
(push)(assert release)(assert (> x 0))(assert (> y 0))(assert (= (select after i) 0))(assert (= (select after j) 0))(check-sat)(pop)
(push)(assert eligible)(assert (= op 0))(assert (<= x (- (select cap i) (select used i))))(assert (> y (- (select cap j) (select used j))))(assert (not accepted))(check-sat)(pop)
(push)(assert reserve)(assert (> N max64))(assert (> i 0))(assert (> j 0))(check-sat)(pop)
