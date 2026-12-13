; Mathematical arithmetic behind the checked signed-i32 constant-stride planner.
; Abstract Euclidean quotient/remainder, not a proof of Java division or lowering.
(set-logic QF_LIA)
(declare-const start Int)
(declare-const end Int)
(declare-const stride Int)
(declare-const subtract Bool)
(declare-const up Bool)
(define-fun mn () Int (- 2147483648))
(define-fun mx () Int 2147483647)
(define-fun delta () Int (ite subtract (- stride) stride))
(define-fun d () Int (ite up (- end start) (- start end)))
(define-fun m () Int (ite up delta (- delta)))
(assert (and (<= mn start) (<= start mx) (<= mn end) (<= end mx) (<= mn stride) (<= stride mx)))
; Widened negation and distance do not overflow signed long.
(push) (assert (or (< delta mn) (> delta 2147483648) (< d (- 4294967295)) (> d 4294967295))) (check-sat) (pop)
; Nonzero correctly directed delta has a positive magnitude at most 2^31.
(push) (assert (ite up (> delta 0) (< delta 0))) (assert (or (< m 1) (> m 2147483648))) (check-sat) (pop)
; Positive-distance quotient witnesses: d-1=q*m+r, 0<=r<m, p=q*m>=q.
; p is a widened product abstraction. These premises are Euclidean facts.
(declare-const q Int)
(declare-const p Int)
(declare-const r Int)
(define-fun trips () Int (ite (<= d 0) 0 (+ 1 q)))
(assert (ite up (> delta 0) (< delta 0)))
(assert (=> (> d 0) (and (<= 0 q) (<= q p) (= (- d 1) (+ p r)) (<= 0 r) (< r m))))
; Trips cannot exceed the positive distance; adding one is safe in signed long.
(push) (assert (> d 0)) (assert (or (< trips 1) (> trips d) (> trips 4294967295))) (check-sat) (pop)
; Constructed penultimate and final offsets satisfy the ceiling witness.
(push) (assert (> d 0)) (assert (or (>= p d) (< (+ p m) d) (>= (- (+ p m) d) m))) (check-sat) (pop)
; Zero distance or reversed endpoints always produces zero trips.
(push) (assert (<= d 0)) (assert (distinct trips 0)) (check-sat) (pop)
; Concrete controls: subtraction of MIN, and exact cap boundary.
(push) (assert subtract) (assert up) (assert (= stride mn)) (assert (= start mn)) (assert (= end 0)) (assert (= q 0)) (assert (= p 0)) (assert (= r 2147483647)) (assert (= trips 1)) (check-sat) (pop)
(push) (assert up) (assert (not subtract)) (assert (= stride 1)) (assert (= start 0)) (assert (= end 64)) (assert (= p q)) (assert (= trips 64)) (check-sat) (pop)
(push) (assert up) (assert (not subtract)) (assert (= stride 1)) (assert (= start 0)) (assert (= end 65)) (assert (= p q)) (assert (= trips 65)) (check-sat) (pop)
(reset)
(set-logic QF_NIA)
(declare-const s Int)
(declare-const k Int)
(declare-const delta Int)
(assert (and (<= (- 2147483648) s) (<= s 2147483647) (<= (- 2147483648) delta) (<= delta 2147483648) (<= 0 k) (<= k 64)))
; Actual capped multiplication and addition fit signed long before i32 guard.
(push) (assert (or (< (* k delta) (- 137438953472)) (> (* k delta) 137438953472))) (check-sat) (pop)
(push) (assert (or (< (+ s (* k delta)) (- 139586437120)) (> (+ s (* k delta)) 139586437119))) (check-sat) (pop)
; A capped final update can still exceed i32: must retain terminal range gate.
(push) (assert (= s 2147483646)) (assert (= delta 2)) (assert (= k 1)) (assert (> (+ s (* k delta)) 2147483647)) (check-sat) (pop)
