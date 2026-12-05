; Abstract two-slot snapshot arbitration with a positive finite version limit.
; Exhaustion denies admission permanently, but retirement and receipt settlement
; remain available. Saturation is safe because no admission can use an exhausted
; snapshot. Atomic coherent steps assumed; no runtime or memory-order proof.
(set-logic QF_LIA)
(declare-const limit Int)
(declare-const capacity Int)
(declare-const siblings Int)
(declare-const a Int)
(declare-const b Int)
(declare-const closed Bool)
(declare-const ver Int)
(declare-const op Int)
(declare-const chooseA Bool)
; 0 empty, 1 active, 2 retired/unsettled, 3 settled. No slot reuse here.
(define-fun live ((s Int)) Int (ite (or (= s 1) (= s 2)) 1 0))
(define-fun busy ((x Int) (y Int)) Int (+ siblings (live x) (live y)))
(define-fun valid ((x Int) (y Int) (v Int)) Bool
  (and (> limit 0) (<= 0 x 3) (<= 0 y 3) (<= 0 v limit)
       (>= siblings 0) (>= capacity 0) (<= (busy x y) capacity)))
(define-fun may-admit ((x Int) (y Int) (c Bool) (v Int) (first Bool)) Bool
  (and (not c) (< v limit) (< (busy x y) capacity) (= (ite first x y) 0)))
(define-fun bump ((v Int)) Int (ite (< v limit) (+ v 1) v))
(define-fun enabled () Bool
  (or (and (= op 0) (may-admit a b closed ver true))
      (and (= op 1) (may-admit a b closed ver false))
      (and (= op 2) (= a 1)) (and (= op 3) (= b 1))
      (and (= op 4) (= a 2)) (and (= op 5) (= b 2))
      (and (= op 6) (not closed))))
(define-fun a2 () Int (ite (and enabled (or (= op 0) (= op 2) (= op 4))) (+ a 1) a))
(define-fun b2 () Int (ite (and enabled (or (= op 1) (= op 3) (= op 5))) (+ b 1) b))
(define-fun closed2 () Bool (or closed (and enabled (= op 6))))
(define-fun v2 () Int (ite enabled (bump ver) ver))
; An old request can commit only from a non-exhausted coherent snapshot.
(define-fun commit-old () Bool
  (and (may-admit a b closed ver chooseA) (= v2 ver) (= (ite chooseA a2 b2) 0)))
(define-fun a3 () Int (ite (and commit-old chooseA) 1 a2))
(define-fun b3 () Int (ite (and commit-old (not chooseA)) 1 b2))
(define-fun v3 () Int (ite commit-old (bump v2) v2))
(define-fun fresh () Bool (may-admit a2 b2 closed2 v2 chooseA))
(define-fun fa () Int (ite (and fresh chooseA) 1 a2))
(define-fun fb () Int (ite (and fresh (not chooseA)) 1 b2))
(assert (valid a b ver))
; 1-4: induction, monotonic finite version, exhaustion and stale admission.
(push)(assert (not (valid a2 b2 v2)))(check-sat)(pop)
(push)(assert (or (< v2 ver) (> v2 limit)))(check-sat)(pop)
(push)(assert (= ver limit))(assert enabled)(assert (or (= op 0) (= op 1)))(check-sat)(pop)
(push)(assert enabled)(assert commit-old)(check-sat)(pop)
; 5-8: old and fresh commit preserve capacity; no post-close or exhausted commit.
(push)(assert (not (valid a3 b3 v3)))(check-sat)(pop)
(push)(assert (not (valid fa fb (ite fresh (bump v2) v2))))(check-sat)(pop)
(push)(assert closed2)(assert (or commit-old fresh))(check-sat)(pop)
(push)(assert (= v2 limit))(assert (or commit-old fresh))(check-sat)(pop)
; 9-12: terminal counter does not prevent cleanup; exact charge and denial.
(push)(assert (= ver limit))(assert (or (and (= op 2) (= a 1)) (and (= op 3) (= b 1)) (and (= op 4) (= a 2)) (and (= op 5) (= b 2))))(assert (not enabled))(check-sat)(pop)
(push)(assert (distinct (busy a2 b2) (+ (busy a b) (ite (and enabled (or (= op 0) (= op 1))) 1 0) (- (ite (and enabled (or (= op 4) (= op 5))) 1 0)))))(check-sat)(pop)
(push)(assert (not enabled))(assert (or (distinct a a2) (distinct b b2) (distinct ver v2) (distinct closed closed2)))(check-sat)(pop)
(push)(assert (= ver limit))(assert (distinct v2 limit))(check-sat)(pop)
; 13-17: nonvacuity at the last version, cleanup, and retry denial.
(push)(assert (= ver (- limit 1)))(assert (= op 0))(assert enabled)(assert (= v2 limit))(check-sat)(pop)
(push)(assert (= ver limit))(assert (= op 2))(assert enabled)(assert (= a2 2))(check-sat)(pop)
(push)(assert (= ver limit))(assert closed)(assert (= op 4))(assert enabled)(assert (= a2 3))(check-sat)(pop)
(push)(assert (= ver (- limit 1)))(assert (= op 4))(assert enabled)(assert (not closed2))(assert (= b2 0))(assert (< (busy a2 b2) capacity))(assert (not fresh))(check-sat)(pop)
(push)(assert (not enabled))(assert commit-old)(assert (= v3 (+ ver 1)))(check-sat)(pop)
