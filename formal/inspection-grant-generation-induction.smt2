; Arbitrary mathematical generation IDs; one grant; atomic protocol steps.
; Phase: 0 absent, 1 queued, 2 running, 3 revoked, 4 physically done.
; This is an abstract safety induction, not Java CAS/JMM or liveness refinement.
(set-logic QF_AUFLIA)
(declare-const n Int)
(declare-const owner Int)
(declare-const p (Array Int Int))
(declare-const a Int)
(declare-const q Int)
(declare-const op Int) ; 0 admit, 1 start, 2 queued timeout, 3 finish, 4 drain, 5 reject queued
(define-fun active ((v Int)) Bool (or (= v 1) (= v 2)))
(define-fun charged ((v Int)) Bool (or (active v) (= v 3)))
(define-fun local ((k Int) (o Int) (s (Array Int Int)) (i Int)) Bool
  (and (>= k 0) (<= 0 o) (<= o k)
       (ite (and (> i 0) (<= i k))
            (and (<= 1 (select s i)) (<= (select s i) 4)
                 (= (active (select s i)) (= o i)))
            (= (select s i) 0))))
(define-fun pre () Bool
  (and (local n owner p q) (local n owner p a) (local n owner p owner) (local n owner p 0)
       (> a 0) (or
        (and (= op 0) (= a (+ n 1)) (= owner 0))
        (and (= op 1) (= a owner) (= (select p a) 1))
        (and (= op 2) (= a owner) (= (select p a) 1))
        (and (= op 3) (= a owner) (= (select p a) 2))
        (and (= op 4) (= (select p a) 3))
        (and (= op 5) (= a owner) (= (select p a) 1)))))
(define-fun nn () Int (ite (= op 0) (+ n 1) n))
(define-fun no () Int (ite (= op 0) a (ite (or (= op 2) (= op 3) (= op 5)) 0 owner)))
(define-fun np () (Array Int Int)
  (store p a (ite (= op 0) 1 (ite (= op 1) 2 (ite (= op 2) 3 4)))))
; Initial, arbitrary-index preservation and owner identity.
; Initial all-absent array is instantiated at arbitrary index q; no const-array extension.
(push) (assert (= (select p q) 0)) (assert (not (local 0 0 p q))) (check-sat) (pop)
(push) (assert pre) (assert (not (local nn no np q))) (check-sat) (pop)
(push) (assert pre) (assert (not (local nn no np no))) (check-sat) (pop)
; Revocation releases grant before publication but retains physical charge.
(push) (assert pre) (assert (= op 2)) (assert (or (= no a) (not (charged (select np a))))) (check-sat) (pop)
; Old drain cannot alter a newer grant or its phase.
(push) (assert pre) (assert (= op 4)) (assert (> owner a)) (assert (or (not (= no owner)) (not (= (select np owner) (select p owner))))) (check-sat) (pop)
; Running phase must retain grant and credit until finish.
(push) (assert pre) (assert (= (select p q) 2)) (assert (not (and (= op 3) (= q a)))) (assert (or (not (= no q)) (not (charged (select np q))))) (check-sat) (pop)
; Nonvacuity and mutation witnesses: old drain, early release, premature slot return.
(push) (assert pre) (assert (= op 4)) (assert (> owner a)) (check-sat) (pop)
(push) (assert pre) (assert (= op 4)) (assert (> owner a)) (assert (not (local nn 0 np owner))) (check-sat) (pop)
(push) (assert pre) (assert (= op 2)) (assert (not (local nn owner np a))) (check-sat) (pop)
(push) (assert pre) (assert (= op 2)) (assert (not (charged (select (store p a 4) a)))) (check-sat) (pop)
(push) (assert pre) (assert (= op 3)) (assert (= (select p a) 2)) (assert (= no 0)) (check-sat) (pop)
