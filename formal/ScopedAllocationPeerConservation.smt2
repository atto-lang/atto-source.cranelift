; Serialized selected claim and arbitrary nonnegative aggregate peer charges.
; The peer aggregate is fixed during one transition; no allocator refinement.
(set-logic QF_LIA)
(declare-const p Int)
(declare-const op Int)
(declare-const a Int)
(declare-const b Int)
(declare-const pa Int)
(declare-const pb Int)
(declare-const ca Int)
(declare-const cb Int)
(define-fun ua ((s Int)) Int (+ pa (ite (= s 0) 0 a)))
(define-fun ub ((s Int)) Int (+ pb (ite (= s 0) 0 b)))
(define-fun inv ((s Int)) Bool (and (<= 0 s 6) (<= 0 (ua s) ca) (<= 0 (ub s) cb)))
(assert (and (> a 0) (> b 0) (>= pa 0) (>= pb 0) (<= ca 18446744073709551615) (<= cb 18446744073709551615) (inv p)))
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
; Counterexample queries: capacity, peer conservation, and release ordering.
(push)(assert (not (inv next)))(check-sat)(pop)
(push)(assert (or (< (ua next) pa) (< (ub next) pb)))(check-sat)(pop)
(push)(assert refund)(assert (or (distinct (ua next) pa) (distinct (ub next) pb)))(check-sat)(pop)
(push)(assert (= op 7))(assert (<= 2 p 5))(assert (distinct p next))(check-sat)(pop)
(push)(assert (and (not reserve) (not refund)))(assert (or (distinct (ua next) (ua p)) (distinct (ub next) (ub p))))(check-sat)(pop)
(push)(assert (= op 0))(assert (not reserve))(assert (distinct next p))(check-sat)(pop)
; Nonvacuous witnesses: exact capacity, one-pool denial, and refund with peers.
(push)(assert reserve)(assert (> pa 0))(assert (> pb 0))(assert (= (ua next) ca))(assert (= (ub next) cb))(check-sat)(pop)
(push)(assert (= p 0))(assert (= op 0))(assert (<= a (- ca (ua p))))(assert (> b (- cb (ub p))))(assert (not reserve))(check-sat)(pop)
(push)(assert refund)(assert (> pa 0))(assert (> pb 0))(assert (= next 0))(check-sat)(pop)
