; Append to ContinuationFullSnapshotRetry.smt2.
; Rank counts each successful allocation, retirement, settlement and close.
; The two-slot coherent atomic model has fixed limits and sibling charge.
; Inductive arithmetic summary for arbitrary finite histories, not hardware
; CAS, physical concurrency, weak memory, fairness or runtime refinement.
(define-fun slot-rank ((p Int) (g Int)) Int
  (- (* 3 g) (ite (= p 1) 2 (ite (= p 2) 1 0))))
(define-fun history-rank ((x Int) (y Int) (gx Int) (gy Int) (c Bool)) Int
  (+ (slot-rank x gx) (slot-rank y gy) (ite c 1 0)))
(define-fun before-rank () Int (history-rank a b ga gb closed))
(define-fun after-rank () Int (history-rank a1 b1 ga1 gb1 c1))
(declare-const snapA Int)
(declare-const snapB Int)
(declare-const snapGA Int)
(declare-const snapGB Int)
(declare-const snapV Int)
(declare-const snapClosed Bool)
(declare-const admittedCount Int)
(define-fun start-rank () Int (history-rank snapA snapB snapGA snapGB snapClosed))
(define-fun next-count () Int (+ admittedCount (ite f1 1 0)))
(define-fun matches-after () Bool
  (and (= snapA a1) (= snapB b1) (= snapGA ga1) (= snapGB gb1)
       (= snapV v1) (= snapClosed c1)))
; 1-3: range, exact one-step rank increment, invariant at successor.
(push) (assert (or (< before-rank 0) (> before-rank (+ (* 6 gmax) 1)))) (check-sat) (pop)
(push) (assert (distinct after-rank (+ before-rank (ite f1 1 0)))) (check-sat) (pop)
(push) (assert (or (< after-rank 0) (> after-rank (+ (* 6 gmax) 1)))) (check-sat) (pop)
; Base: captured current state has count zero. Induction hypothesis
; represents the exact rank delta for any preceding finite history.
(push) (assert (= snapA a)) (assert (= snapB b)) (assert (= snapGA ga))
  (assert (= snapGB gb)) (assert (= snapV v)) (assert (= snapClosed closed))
  (assert (= admittedCount 0)) (assert (distinct before-rank (+ start-rank admittedCount))) (check-sat) (pop)
(assert (and (valid snapA snapB snapGA snapGB snapV)
  (>= admittedCount 0) (= before-rank (+ start-rank admittedCount))
  (<= snapV v) (=> snapClosed closed)))
; 5: induction step for arbitrary prefix count.
(push) (assert (distinct after-rank (+ start-rank next-count))) (check-sat) (pop)
; 6: no full snapshot ABA after any nonempty admitted history.
(push) (assert (> next-count 0)) (assert matches-after) (check-sat) (pop)
; 7: history count bounded by remaining rank budget.
(push) (assert (> next-count (- (+ (* 6 gmax) 1) start-rank))) (check-sat) (pop)
; 8: at saturation, every admitted cleanup/close still advances rank.
(push) (assert (= v vmax)) (assert f1) (assert (<= after-rank before-rank)) (check-sat) (pop)
; 9: upper rank bound prevents any additional admitted operation.
(push) (assert (= before-rank (+ (* 6 gmax) 1))) (assert f1) (check-sat) (pop)
; 10: denial consumes no rank or admitted-history budget.
(push) (assert (not f1)) (assert (or (distinct after-rank before-rank)
  (distinct next-count admittedCount))) (check-sat) (pop)
; 11-14: nonvacuity at saturation, maximum rank, ordinary allocation,
; and a multi-step abstract prefix compatible with a stale snapshot.
(push) (assert (= v vmax)) (assert (= a 2)) (assert pick1) (assert (= op1 2))
  (assert f1) (assert (= v1 v)) (assert (> after-rank before-rank)) (check-sat) (pop)
(push) (assert (= before-rank (+ (* 6 gmax) 1))) (assert (not f1)) (check-sat) (pop)
(push) (assert (= op1 0)) (assert f1) (assert (= after-rank (+ before-rank 1))) (check-sat) (pop)
(push) (assert (> admittedCount 1)) (assert f1) (assert (not matches-after)) (check-sat) (pop)
