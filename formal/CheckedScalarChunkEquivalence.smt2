; Mathematical equivalence of 255 monotone checked i64 increments and
; fifteen chunks of 17 increments. Not compiler refinement or physical stack.
(set-logic QF_LIA)
(define-fun lo () Int (- 9223372036854775808))
(define-fun hi () Int 9223372036854775807)
(define-fun legal ((x Int)) Bool (and (<= lo x) (<= x hi)))
(declare-const a Int)
(declare-const k Int)
(declare-const j Int)
; Every intermediate result of a successful full chain remains in range.
(push)
(assert (and (legal a) (legal (+ a 255)) (<= 0 k) (<= k 15) (<= 0 j) (<= j 17) (<= (+ (* 17 k) j) 255) (not (legal (+ a (* 17 k) j)))))
(check-sat)
(pop)
; Every step belongs to a unique chunk (use two candidates).
(declare-const k2 Int)
(declare-const j2 Int)
(push)
(assert (and (<= 0 k) (< k 15) (<= 1 j) (<= j 17) (<= 0 k2) (< k2 15) (<= 1 j2) (<= j2 17) (= (+ (* 17 k) j) (+ (* 17 k2) j2)) (or (not (= k k2)) (not (= j j2)))))
(check-sat)
(pop)
; A legal input with overflow at a step cannot have legal final result.
(push)
(assert (and (legal a) (<= 0 k) (< k 15) (<= 1 j) (<= j 17) (not (legal (+ a (* 17 k) j))) (legal (+ a 255))))
(check-sat)
(pop)
; Chunk-boundary step from a valid state is exactly the sequential result.
(push)
(assert (and (legal a) (<= 0 k) (< k 15) (not (= (+ (+ a (* 17 k)) 17) (+ a (* 17 (+ k 1)))))))
(check-sat)
(pop)
; Nonvacuous successful minimum input.
(push)
(assert (and (= a lo) (legal (+ a 255))))
(check-sat)
(pop)
; First failure is inside a chunk, not necessarily at its boundary.
(push)
(assert (and (= a (- hi 3)) (= k 0) (= j 4) (legal (+ a (* 17 k) (- j 1))) (not (legal (+ a (* 17 k) j)))))
(check-sat)
(pop)
; Mutation: omit the last increment, allowing a previously overflowing input.
(push)
(assert (and (= a (- hi 254)) (legal (+ a 254)) (not (legal (+ a 255)))))
(check-sat)
(pop)
