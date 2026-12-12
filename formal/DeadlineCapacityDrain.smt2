; Aggregate deadline reservation conservation and conditional drain progress.
; Arbitrary finite capacity; atomic transitions, nonnegative sibling debt.
; Counts only: identity, scheduling fairness and runtime refinement are not modeled.
(set-logic QF_LIA)
(declare-const capacity Int)
(declare-const u Int)
(declare-const r Int)
(declare-const s Int)
(declare-const other Int)
(declare-const debt Int)
(declare-const terminal Bool)
(declare-const retired Bool)
(declare-const op Int)
(define-fun inv ((a Int) (b Int) (c Int) (o Int) (d Int) (t Bool) (f Bool)) Bool
  (and (> capacity 0) (>= a 0) (>= b 0) (>= c 0) (= (+ a b c) capacity)
       (>= o 0) (= d (+ b o)) (=> (not t) (= c 0))
       (=> f (and t (= d 0)))))
; 0 reserve, 1 terminal winner, 2 settle, 3 sibling release, 4 sibling acquire, 5 claim.
(define-fun enabled ((k Int)) Bool
  (or (and (= k 0) (not terminal) (> u 0))
      (and (= k 1) (not terminal))
      (and (= k 2) terminal (> r 0))
      (and (= k 3) (> other 0))
      (and (= k 4) (not terminal))
      (and (= k 5) terminal (not retired) (= debt 0))))
(define-fun fire ((k Int)) Bool (and (= op k) (enabled k)))
(define-fun u2 () Int (- u (ite (fire 0) 1 0)))
(define-fun r2 () Int (+ r (ite (fire 0) 1 0) (- (ite (fire 2) 1 0))))
(define-fun s2 () Int (+ s (ite (fire 2) 1 0)))
(define-fun o2 () Int (+ other (ite (fire 4) 1 0) (- (ite (fire 3) 1 0))))
(define-fun d2 () Int (+ debt (ite (fire 0) 1 0) (ite (fire 4) 1 0) (- (ite (fire 2) 1 0)) (- (ite (fire 3) 1 0))))
(define-fun t2 () Bool (or terminal (fire 1)))
(define-fun f2 () Bool (or retired (fire 5)))
(define-fun rank ((d Int) (f Bool)) Int (+ d (ite f 0 1)))
(assert (> capacity 0))
; 1 initial invariant, 2 induction.
(push)(assert (>= other 0))(assert (not (inv capacity 0 0 other other false false)))(check-sat)(pop)
(assert (inv u r s other debt terminal retired))
(push)(assert (not (inv u2 r2 s2 o2 d2 t2 f2)))(check-sat)(pop)
; 3-6: terminal winner preserves debt, no retirement with debt, no new reservations,
; no settlement without a reservation.
(push)(assert (fire 1))(assert (or (distinct r2 r) (distinct d2 debt)))(check-sat)(pop)
(push)(assert (> debt 0))(assert (fire 5))(check-sat)(pop)
(push)(assert terminal)(assert (or (fire 0) (fire 4)))(check-sat)(pop)
(push)(assert (= r 0))(assert (fire 2))(check-sat)(pop)
; 7-10: exact denial, strictly decreasing terminal rank, enabled drain and terminal quiet.
(push)(assert (not (enabled op)))(assert (or (distinct u u2) (distinct r r2) (distinct s s2) (distinct other o2) (distinct debt d2) (distinct terminal t2) (distinct retired f2)))(check-sat)(pop)
(push)(assert terminal)(assert (enabled op))(assert (>= (rank d2 f2) (rank debt retired)))(check-sat)(pop)
(push)(assert terminal)(assert (not retired))(assert (not (or (enabled 2) (enabled 3) (enabled 5))))(check-sat)(pop)
(push)(assert retired)(assert (enabled op))(check-sat)(pop)
; 11-15: feasibility controls (invariant-state witnesses, not global reachability).
(push)(assert (= r capacity))(assert (> capacity 1))(assert (fire 1))(assert (= r2 capacity))(check-sat)(pop)
(push)(assert terminal)(assert (> r 1))(assert (fire 2))(assert (= r2 (- r 1)))(check-sat)(pop)
(push)(assert terminal)(assert (= r 0))(assert (> other 0))(assert (fire 3))(check-sat)(pop)
(push)(assert (fire 5))(assert (= (rank d2 f2) 0))(check-sat)(pop)
(push)(assert terminal)(assert (= r 1))(assert (= other 0))(assert (fire 2))(assert (= d2 0))(assert (not f2))(check-sat)(pop)
