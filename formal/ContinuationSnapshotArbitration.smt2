; Reference: versioned atomic admission from a coherent snapshot.
; Two selected non-reused slots and an arbitrary fixed number of occupied siblings.
; Mathematical nonwrapping version; not a hardware CAS, memory-model or liveness proof.
(set-logic QF_LIA)
(declare-const capacity Int)
(declare-const siblings Int)
(declare-const a Int)
(declare-const b Int)
(declare-const closed Bool)
(declare-const ver Int)
(declare-const op Int)
(declare-const chooseA Bool)
; 0 empty, 1 active, 2 physical retirement with receipt outstanding, 3 settled.
(define-fun live ((s Int)) Int (ite (or (= s 1) (= s 2)) 1 0))
(define-fun busy ((x Int) (y Int)) Int (+ siblings (live x) (live y)))
(define-fun valid ((x Int) (y Int) (v Int)) Bool
  (and (<= 0 x 3) (<= 0 y 3) (>= v 0) (>= siblings 0)
       (>= capacity 0) (<= (busy x y) capacity)))
(define-fun may-admit ((x Int) (y Int) (c Bool) (first Bool)) Bool
  (and (not c) (< (busy x y) capacity) (= (ite first x y) 0)))
; 0/1 admit A/B; 2/3 retire A/B; 4/5 settle A/B; 6 close.
(define-fun enabled () Bool
  (or (and (= op 0) (may-admit a b closed true))
      (and (= op 1) (may-admit a b closed false))
      (and (= op 2) (= a 1)) (and (= op 3) (= b 1))
      (and (= op 4) (= a 2)) (and (= op 5) (= b 2))
      (and (= op 6) (not closed))))
(define-fun a2 () Int (ite (and enabled (or (= op 0) (= op 2) (= op 4))) (+ a 1) a))
(define-fun b2 () Int (ite (and enabled (or (= op 1) (= op 3) (= op 5))) (+ b 1) b))
(define-fun closed2 () Bool (or closed (and enabled (= op 6))))
(define-fun v2 () Int (+ ver (ite enabled 1 0)))
; Second request was checked against the original coherent snapshot.
; Version equality authenticates that snapshot at the linearization point.
(define-fun commit-old () Bool
  (and (may-admit a b closed chooseA) (= v2 ver) (= (ite chooseA a2 b2) 0)))
(define-fun a3 () Int (ite (and commit-old chooseA) 1 a2))
(define-fun b3 () Int (ite (and commit-old (not chooseA)) 1 b2))
(define-fun v3 () Int (+ v2 (ite commit-old 1 0)))
; A fresh retry always checks the new state, including closure and capacity.
(define-fun commit-fresh () Bool (may-admit a2 b2 closed2 chooseA))
(define-fun fa () Int (ite (and commit-fresh chooseA) 1 a2))
(define-fun fb () Int (ite (and commit-fresh (not chooseA)) 1 b2))
(assert (valid a b ver))
; 1-5: transition preservation, charge conservation, close monotonicity,
; receipt retention, and denial stutter.
(push) (assert (not (valid a2 b2 v2))) (check-sat) (pop)
(push) (assert (distinct (busy a2 b2) (+ (busy a b)
  (ite (and enabled (or (= op 0) (= op 1))) 1 0)
  (- (ite (and enabled (or (= op 4) (= op 5))) 1 0))))) (check-sat) (pop)
(push) (assert closed) (assert (not closed2)) (check-sat) (pop)
(push) (assert enabled) (assert (or (= op 2) (= op 3)))
  (assert (distinct (busy a2 b2) (busy a b))) (check-sat) (pop)
(push) (assert (not enabled)) (assert (or (distinct a a2) (distinct b b2)
  (distinct closed closed2) (distinct ver v2))) (check-sat) (pop)
; 6-9: stale snapshot rejection, composed invariant, no commit after close,
; and fresh retry safety. No version wrap/reuse is modeled.
(push) (assert enabled) (assert commit-old) (check-sat) (pop)
(push) (assert (not (valid a3 b3 v3))) (check-sat) (pop)
(push) (assert closed2) (assert commit-old) (check-sat) (pop)
(push) (assert (not (valid fa fb (+ v2 (ite commit-fresh 1 0))))) (check-sat) (pop)
; 10: closure does not block valid settlement of already charged receipts.
(push) (assert closed) (assert (or (and (= op 4) (= a 2)) (and (= op 5) (= b 2))))
  (assert (not enabled)) (check-sat) (pop)
; 11-14: feasibility controls: competing last-credit allocation, close race,
; fresh retry after settlement and a physical-retirement receipt at capacity.
(push) (assert (and (= a 0) (= b 0) (not closed) (= capacity (+ siblings 1))
  (= op 0) (not chooseA) enabled (may-admit a b closed false) (not commit-old)
  (not commit-fresh))) (check-sat) (pop)
(push) (assert (and (= a 0) (not closed) (< (busy a b) capacity) (= op 6)
  chooseA enabled (may-admit a b closed true) (not commit-old) (not commit-fresh))) (check-sat) (pop)
(push) (assert (and (= a 2) (= b 0) (not closed) (= (busy a b) capacity)
  (= op 4) (not chooseA) enabled (not commit-old) commit-fresh)) (check-sat) (pop)
(push) (assert (and (= a 1) (= b 0) (not closed) (= (busy a b) capacity)
  (= op 2) (not chooseA) enabled (= a2 2) (not commit-fresh))) (check-sat) (pop)
; 15-16: actual version-check deletion mutant must expose both failures.
; The workflow rewrites ONLY the version comparison and replays these queries.
(push) (assert (> (busy a3 b3) capacity)) (check-sat) (pop)
(push) (assert closed2) (assert commit-old) (check-sat) (pop)
