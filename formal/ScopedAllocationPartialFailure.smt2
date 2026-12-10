; Two nonzero pool requests, serialized synchronous allocation/release callbacks.
; Phase: 0 vacant, 1 charged, 2 first backed, 3 both backed,
; 4 rollback first, 5 second remains, 6 drained. No pointer/allocator proof.
(set-logic QF_LIA)
(declare-const p Int)
(declare-const op Int)
(declare-const a Int)
(declare-const b Int)
(declare-const pa Int)
(declare-const pb Int)
(declare-const ca Int)
(declare-const cb Int)
(define-fun charge ((q Int) (n Int)) Int (ite (= q 0) 0 n))
(define-fun live-a ((q Int)) Bool (or (= q 2) (= q 3) (= q 4)))
(define-fun live-b ((q Int)) Bool (or (= q 3) (= q 5)))
(define-fun ua ((q Int)) Int (+ pa (charge q a)))
(define-fun ub ((q Int)) Int (+ pb (charge q b)))
(define-fun inv ((q Int)) Bool (and (<= 0 q 6) (<= (ua q) ca) (<= (ub q) cb)))
(assert (and (<= 1 a) (<= 1 b) (<= 0 pa) (<= 0 pb) (<= ca 18446744073709551615) (<= cb 18446744073709551615) (inv p)))
(define-fun reserve () Bool (and (= op 0) (= p 0) (<= a (- ca pa)) (<= b (- cb pb))))
(define-fun first-ok () Bool (and (= op 1) (= p 1)))
(define-fun first-fail () Bool (and (= op 2) (= p 1)))
(define-fun second-ok () Bool (and (= op 3) (= p 2)))
(define-fun second-fail () Bool (and (= op 4) (= p 2)))
(define-fun free-a () Bool (and (= op 5) (or (= p 3) (= p 4))))
(define-fun free-b () Bool (and (= op 6) (= p 5)))
(define-fun refund () Bool (and (= op 7) (= p 6)))
(define-fun np () Int (ite reserve 1 (ite first-ok 2 (ite first-fail 6 (ite second-ok 3 (ite second-fail 4 (ite free-a (ite (= p 3) 5 6) (ite free-b 6 (ite refund 0 p)))))))))
; 1: accounting bounds preserved.
(push)(assert (not (inv np)))(check-sat)(pop)
; 2: refund must not be admitted with any live backing.
(push)(assert refund)(assert (or (live-a p) (live-b p)))(check-sat)(pop)
; 3: partial failure retains first allocation and both reservations.
(push)(assert second-fail)(assert (or (not (live-a np)) (live-b np) (distinct (ua np) (ua p)) (distinct (ub np) (ub p))))(check-sat)(pop)
; 4: successful first release leaves second backing intact if previously backed.
(push)(assert free-a)(assert (= p 3))(assert (or (live-a np) (not (live-b np))))(check-sat)(pop)
; 5: no refund of either pool during physical release events.
(push)(assert (or free-a free-b))(assert (or (distinct (ua np) (ua p)) (distinct (ub np) (ub p))))(check-sat)(pop)
; 6: refund restores peer charge, both pools, exactly once.
(push)(assert refund)(assert (or (distinct np 0) (distinct (ua np) pa) (distinct (ub np) pb)))(check-sat)(pop)
; 7: denied action stutters.
(push)(assert (not (or reserve first-ok first-fail second-ok second-fail free-a free-b refund)))(assert (distinct p np))(check-sat)(pop)
; 8: initial allocation failure creates no live backing but retains charge.
(push)(assert first-fail)(assert (or (live-a np) (live-b np) (distinct (ua np) (ua p)) (distinct (ub np) (ub p))))(check-sat)(pop)
; 9-12: nonvacuous witnesses.
(push)(assert reserve)(assert (= (ua np) ca))(assert (= (ub np) cb))(check-sat)(pop)
(push)(assert second-fail)(assert (live-a np))(check-sat)(pop)
(push)(assert free-a)(assert (= p 3))(assert (live-b np))(check-sat)(pop)
(push)(assert refund)(assert (= np 0))(check-sat)(pop)
