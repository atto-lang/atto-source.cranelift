; Abstract task-owned checkpoint phase and dispatch-local saturating charge.
; Models integer arithmetic, not floating-point execution or guest safepoints.
; M is the exact representation cap: u64 or JS Number.MAX_SAFE_INTEGER.
(set-logic QF_LIA)
(declare-const i Int)
(declare-const M Int)
(declare-const p Int)
(declare-const a Int)
(declare-const b Int)
(declare-const c Int)
(declare-const k Int)
(define-fun cross ((x Int) (w Int)) Int (ite (>= (+ x w) i) 1 0))
(define-fun advance ((x Int) (w Int)) Int (ite (>= (+ x w) i) (- (+ x w) i) (+ x w)))
(define-fun sat ((x Int)) Int (ite (> x M) M x))
(define-fun overdue ((x Int)) Bool (>= x 512))
; Linearized multiplication by the selected fixed interval.
(define-fun units ((n Int)) Int (ite (= i 128) (* 128 n) (* 512 n)))
(assert (and (or (= i 128) (= i 512)) (or (= M 18446744073709551615) (= M 9007199254740991)) (<= 0 p) (< p i) (<= 1 a) (<= a i) (<= 1 b) (<= b i) (<= 0 c) (<= c M) (>= k 0)))
(push) (assert (not (and (<= 0 (advance p a)) (< (advance p a) i)))) (check-sat) (pop)
(push) (assert (<= (+ a b) i)) (assert (not (= (advance (advance p a) b) (advance p (+ a b))))) (check-sat) (pop)
(push) (assert (<= (+ a b) i)) (assert (not (= (+ (cross p a) (cross (advance p a) b)) (cross p (+ a b))))) (check-sat) (pop)
; Inductive step: total work = interval * cumulative polls + phase.
(push) (assert (not (= (+ (units k) p a) (+ (units (+ k (cross p a))) (advance p a))))) (check-sat) (pop)
; Redispatch may reset charge but must retain phase. Two batches separated by
; redispatch still preserve the task-owned poll ledger.
(push) (assert (not (= (+ (units k) p a b) (+ (units (+ k (cross p a) (cross (advance p a) b))) (advance (advance p a) b))))) (check-sat) (pop)
(push) (assert (not (= (sat (+ (sat (+ c a)) b)) (sat (+ c a b))))) (check-sat) (pop)
(push) (assert (not (and (<= c (sat (+ c a))) (<= (sat (+ c a)) M)))) (check-sat) (pop)
(push) (assert (overdue c)) (assert (not (overdue (sat (+ c a))))) (check-sat) (pop)
(push) (assert (= c M)) (assert (not (= (sat (+ c a)) M))) (check-sat) (pop)
; Negative controls: reset phase, wrap charge, and reset overdue mid-dispatch.
(push) (assert (not (= (cross p a) (cross 0 a)))) (check-sat) (pop)
(push) (assert (> (+ c a) M)) (assert (not (= (- (+ c a) M 1) (sat (+ c a))))) (check-sat) (pop)
(push) (assert (overdue c)) (assert (not (overdue (sat a)))) (check-sat) (pop)
; Non-vacuity: both cap/interval families have a valid boundary crossing.
(push) (assert (= M 18446744073709551615)) (assert (= i 128)) (assert (= (cross p a) 1)) (check-sat) (pop)
(push) (assert (= M 9007199254740991)) (assert (= i 512)) (assert (= (cross p a) 1)) (check-sat) (pop)
