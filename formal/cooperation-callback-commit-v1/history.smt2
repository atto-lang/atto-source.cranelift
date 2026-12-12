; Append to the canonical serialized callback model. Ghost ledgers are unbounded.
; A = all admitted work in task lifetime, E = work since last admitted redispatch.
; Fixed I and M per task; no assumption of scheduler completion or fairness.
(declare-const A Int)
(declare-const E Int)
(define-fun boundary-work ((n Int)) Int (ite (= I 128) (* 128 n) (* 512 n)))
(define-fun clamp ((n Int)) Int (ite (> n M) M n))
(define-fun history ((a Int) (e Int) (phase Int) (counter Int) (attempts Int)) Bool
  (and (<= 0 e) (<= e a) (>= attempts 0) (<= 0 phase) (< phase I)
       (= a (+ (boundary-work attempts) phase)) (= counter (clamp e))))
(define-fun A2 () Int (ite admitted (+ A w) A))
(define-fun E2 () Int (ite reset 0 (ite admitted (+ E w) E)))
; Initial zero state establishes the invariant.
(push) (assert (not (history 0 0 0 0 0))) (check-sat) (pop)
(assert (history A E p c calls))
; Induction over any legal serialized transition, including exceptional exits.
(push) (assert (not (history A2 E2 p2 c2 calls2))) (check-sat) (pop)
; Attempt count is exact Euclidean quotient of total work, not epoch work.
(push) (assert (not (and (<= (boundary-work calls2) A2) (< A2 (boundary-work (+ calls2 1)))))) (check-sat) (pop)
; Saturation does not lose global work or phase.
(push) (assert admitted) (assert (> E2 M)) (assert (not (and (= c2 M) (= A2 (+ (boundary-work calls2) p2))))) (check-sat) (pop)
; Redispatch resets epoch accounting only; all attempts and global work survive.
(push) (assert reset) (assert (not (and (= E2 0) (= c2 0) (= A2 A) (= calls2 calls) (= p2 p)))) (check-sat) (pop)
; Nonvacuity: a saturated epoch, redispatch with nonzero phase, and throwing exit.
(push) (assert admitted) (assert (> E2 M)) (check-sat) (pop)
(push) (assert reset) (assert (> p 0)) (assert (> E 0)) (check-sat) (pop)
(push) (assert finish) (assert (= event 3)) (assert (> calls 0)) (check-sat) (pop)
