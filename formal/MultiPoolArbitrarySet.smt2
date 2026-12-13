; Arbitrary finite-set atomic reservation/release.
; Arrays model an arbitrary finite pool domain [0,N); selected pool amounts
; change atomically or the operation stutters. Mathematical accounting with uint64 caps.
(set-logic ALL)
(declare-const N Int)
(declare-const cap (Array Int Int))
(declare-const used (Array Int Int))
(declare-const chosen (Array Int Bool))
(declare-const amount (Array Int Int))
(declare-const k Int)
(define-fun max64 () Int 18446744073709551615)
(define-fun valid ((p Int)) Bool (and (<= 0 p) (< p N)))
(define-fun inv ((u (Array Int Int))) Bool
 (forall ((p Int)) (=> (valid p) (and (<= 0 (select u p)) (<= (select u p) (select cap p)) (<= 0 (select cap p)) (<= (select cap p) max64)))))
(define-fun nonempty () Bool (exists ((p Int)) (and (valid p) (select chosen p))))
(define-fun amounts-valid () Bool (forall ((p Int)) (=> (and (valid p) (select chosen p)) (>= (select amount p) 0))))
(define-fun reserve-ok () Bool (forall ((p Int)) (=> (and (valid p) (select chosen p)) (<= (select amount p) (- (select cap p) (select used p))))))
(define-fun release-ok () Bool (forall ((p Int)) (=> (and (valid p) (select chosen p)) (<= (select amount p) (select used p)))))
(declare-const reserve Bool)
(define-fun accepted () Bool (and nonempty amounts-valid (ite reserve reserve-ok release-ok)))
(define-fun after () (Array Int Int) (lambda ((p Int))
 (ite (and (valid p) (select chosen p) accepted)
   (ite reserve (+ (select used p) (select amount p)) (- (select used p) (select amount p)))
   (select used p))))
(assert (> N 0))
(assert (valid k))
(assert (inv cap))
(assert (inv used))
; 1. Initial zero ledger is within every valid capacity.
(push)(assert (not (inv ((as const (Array Int Int)) 0))))(check-sat)(pop)
; 2. An accepted arbitrary-set operation preserves every pool bound.
(push)(assert accepted)(assert (not (inv after)))(check-sat)(pop)
; 3. Denial leaves the complete ledger unchanged.
(push)(assert (not accepted))(assert (exists ((p Int)) (distinct (select after p) (select used p))))(check-sat)(pop)
; 4. Pools outside the selected set are unchanged.
(push)(assert (exists ((p Int)) (and (valid p) (not (select chosen p)) (distinct (select after p) (select used p)))))(check-sat)(pop)
; 5. Each selected pool changes by exactly its amount on acceptance.
(push)(assert accepted)(assert (exists ((p Int)) (and (valid p) (select chosen p) (distinct (select after p) (ite reserve (+ (select used p) (select amount p)) (- (select used p) (select amount p)))))))(check-sat)(pop)
; 6. Accepted reservation never exceeds uint64 capacity.
(push)(assert (and accepted reserve))(assert (exists ((p Int)) (and (valid p) (> (select after p) max64))))(check-sat)(pop)
; 7. Accepted release never underflows.
(push)(assert (and accepted (not reserve)))(assert (exists ((p Int)) (and (valid p) (< (select after p) 0))))(check-sat)(pop)
; 8. Empty selection is denied.
(push)(assert (forall ((p Int)) (=> (valid p) (not (select chosen p)))))(assert accepted)(check-sat)(pop)
; 9. Negative requested amount is denied.
(push)(assert (exists ((p Int)) (and (valid p) (select chosen p) (< (select amount p) 0))))(assert accepted)(check-sat)(pop)
; 10. One pool short means the entire set is denied.
(push)(assert (exists ((p Int)) (and (valid p) (select chosen p) (> (select amount p) (- (select cap p) (select used p))))))(assert reserve)(assert accepted)(check-sat)(pop)
; 11. One pool cannot release more than its usage.
(push)(assert (exists ((p Int)) (and (valid p) (select chosen p) (> (select amount p) (select used p)))))(assert (not reserve))(assert accepted)(check-sat)(pop)
; Witnesses: valid reserve, release, denial, and very large finite N.
(push)(assert (= N 1))(assert (= k 0))(assert (= cap ((as const (Array Int Int)) 10)))(assert (= used ((as const (Array Int Int)) 2)))(assert (= chosen ((as const (Array Int Bool)) true)))(assert (= amount ((as const (Array Int Int)) 3)))(assert reserve)(assert accepted)(check-sat)(pop)
(push)(assert (= N 1))(assert (= k 0))(assert (= cap ((as const (Array Int Int)) 10)))(assert (= used ((as const (Array Int Int)) 5)))(assert (= chosen ((as const (Array Int Bool)) true)))(assert (= amount ((as const (Array Int Int)) 3)))(assert (not reserve))(assert accepted)(check-sat)(pop)
(push)(assert (= N 1))(assert (= k 0))(assert (= cap ((as const (Array Int Int)) 10)))(assert (= used ((as const (Array Int Int)) 9)))(assert (= chosen ((as const (Array Int Bool)) true)))(assert (= amount ((as const (Array Int Int)) 2)))(assert reserve)(assert (not accepted))(check-sat)(pop)
(push)(assert (= N 18446744073709551616))(assert (= k 0))(assert (= cap ((as const (Array Int Int)) 10)))(assert (= used ((as const (Array Int Int)) 0)))(assert (= chosen ((as const (Array Int Bool)) true)))(assert (= amount ((as const (Array Int Int)) 1)))(assert reserve)(assert accepted)(check-sat)(pop)
