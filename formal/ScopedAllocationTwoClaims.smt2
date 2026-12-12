; Abstract serialized two-claim, two-pool accounting. No concrete allocator refinement.
(set-logic QF_LIA)
(declare-const p Int)
(declare-const q Int)
(declare-const op Int)
(declare-const a Int)
(declare-const b Int)
(declare-const x Int)
(declare-const y Int)
(declare-const ca Int)
(declare-const cb Int)
(define-fun charged ((s Int) (n Int)) Int (ite (= s 0) 0 n))
(define-fun live ((s Int)) Bool (or (= s 2) (= s 3) (= s 4) (= s 5)))
(define-fun ua ((s Int)) Int (+ (charged s a) (charged q x)))
(define-fun ub ((s Int)) Int (+ (charged s b) (charged q y)))
(define-fun inv ((s Int)) Bool (and (<= 0 s 6) (<= 0 (ua s) ca) (<= 0 (ub s) cb)))
(assert (and (<= 0 q 6) (> a 0) (> b 0) (> x 0) (> y 0) (inv p)))
(define-fun reserve () Bool (and (= op 0) (= p 0) (<= a (- ca (ua p))) (<= b (- cb (ub p)))))
(define-fun refund () Bool (and (= op 7) (= p 6)))
(define-fun next () Int
 (ite reserve 1
 (ite (and (= op 1) (= p 1)) 2
 (ite (and (= op 2) (= p 1)) 6
 (ite (and (= op 3) (= p 2)) 3
 (ite (and (= op 4) (= p 2)) 4
 (ite (and (= op 5) (= p 3)) 5
 (ite (and (= op 5) (= p 4)) 6
 (ite (and (= op 6) (= p 5)) 6
 (ite refund 0 p))))))))))
; 1: both capacity bounds and nonnegative accounting are inductive.
(push)(assert (not (inv next)))(check-sat)(pop)
; 2: a live claim cannot refund.
(push)(assert refund)(assert (live p))(check-sat)(pop)
; 3: refund restores exactly the other claim's charge.
(push)(assert refund)(assert (or (distinct (ua next) (charged q x)) (distinct (ub next) (charged q y))))(check-sat)(pop)
; 4: reserve charges both pools atomically.
(push)(assert reserve)(assert (or (distinct (ua next) (+ (ua p) a)) (distinct (ub next) (+ (ub p) b))))(check-sat)(pop)
; 5: internal phase changes preserve both charges.
(push)(assert (and (not reserve) (not refund)))(assert (or (distinct (ua next) (ua p)) (distinct (ub next) (ub p))))(check-sat)(pop)
; 6: a denied reserve cannot change phase.
(push)(assert (= op 0))(assert (not reserve))(assert (distinct next p))(check-sat)(pop)
; 7: a denied refund cannot change phase.
(push)(assert (= op 7))(assert (not refund))(assert (distinct next p))(check-sat)(pop)
; 8: both physical-release paths retain the charge until refund.
(push)(assert (or (= op 5) (= op 6)))(assert (or (distinct (ua next) (ua p)) (distinct (ub next) (ub p))))(check-sat)(pop)
; 9-11: nonvacuous coexistence, capacity denial and refund witnesses.
(push)(assert reserve)(assert (live q))(assert (= (ua next) ca))(assert (= (ub next) cb))(check-sat)(pop)
(push)(assert (= p 0))(assert (= op 0))(assert (<= a (- ca (ua p))))(assert (> b (- cb (ub p))))(assert (not reserve))(check-sat)(pop)
(push)(assert refund)(assert (live q))(assert (= next 0))(check-sat)(pop)
