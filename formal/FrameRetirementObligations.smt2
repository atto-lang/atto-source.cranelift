; Abstract two aggregate obligation kinds, sequential mutex-linearized transitions.
; A and B represent arbitrary distinct ticket cells in one domain, not all frames.
; A historical issued ticket H is strictly below the next-ticket counter N.
; Cancel preflight is assumed to inspect every live cell before any mutation.
; No caller aggregation, destructor, scheduler, byte-level or implementation proof.
(set-logic QF_LIA)
(define-fun max64 () Int 18446744073709551615)
(declare-const n Int)
(declare-const a Int)
(declare-const b Int)
(declare-const h Int)
(declare-const op Int) ; 0 retain A, 1 retain B, 2 release A, 3 release B, 4 noop
(declare-const supplied Int)
(declare-const bound Bool)
(define-fun inv ((next Int) (x Int) (y Int)) Bool
  (and (<= 1 next) (<= next max64) (<= 0 x) (< x next) (<= 0 y) (< y next)
       (or (= x 0) (= y 0) (distinct x y))))
(define-fun admit () Bool
  (and bound (or (and (= op 0) (= a 0) (< n max64))
                 (and (= op 1) (= b 0) (< n max64))
                 (and (= op 2) (> a 0) (= supplied a))
                 (and (= op 3) (> b 0) (= supplied b)))))
(define-fun nn () Int (ite (and admit (or (= op 0) (= op 1))) (+ n 1) n))
(define-fun na () Int (ite (and admit (= op 0)) n (ite (and admit (= op 2)) 0 a)))
(define-fun nb () Int (ite (and admit (= op 1)) n (ite (and admit (= op 3)) 0 b)))
; Base and inductive step, including denied operations.
(push) (assert (not (inv 1 0 0))) (check-sat) (pop)
(assert (inv n a b))
(push) (assert (not (inv nn na nb))) (check-sat) (pop)
; Previously issued IDs cannot be reissued, even at exhaustion.
(push) (assert (and (> h 0) (< h n) admit (or (= op 0) (= op 1)) (= h (ite (= op 0) na nb)))) (check-sat) (pop)
(push) (assert (= n max64)) (assert (and admit (or (= op 0) (= op 1)))) (check-sat) (pop)
; Exact live ticket required for release; wrong-kind live ticket cannot settle A.
(push) (assert (and (= op 2) admit (or (= a 0) (distinct supplied a)))) (check-sat) (pop)
(push) (assert (and (= op 2) (> b 0) (= supplied b) admit)) (check-sat) (pop)
; Denial preserves the ledger; parked carriers cannot mutate it.
(push) (assert (not admit)) (assert (or (distinct nn n) (distinct na a) (distinct nb b))) (check-sat) (pop)
(push) (assert (not bound)) (assert admit) (check-sat) (pop)
; Arbitrary cell pair included in preflight; no retirement with either live.
(define-fun retire () Bool (and bound (= a 0) (= b 0)))
(push) (assert retire) (assert (or (> a 0) (> b 0))) (check-sat) (pop)
; Controls: wrapping increment, wrong-kind release, partial preflight, parked mutation.
(push) (assert (= n max64)) (assert (= a 0)) (assert bound) (assert (not (inv 0 n b))) (check-sat) (pop)
(push) (assert (and bound (> a 0) (> b 0) (= supplied b) (= op 2) (not admit))) (check-sat) (pop)
(push) (assert (and bound (= a 0) (> b 0) (not retire))) (check-sat) (pop)
(push) (assert (and (not bound) (= a 0) (< n max64) (= op 0) (not admit))) (check-sat) (pop)
; Additional obligations inspect actual transition outputs, for both ticket kinds.
(push) (assert admit) (assert (or (= op 0) (= op 1))) (assert (or (distinct (ite (= op 0) na nb) n) (distinct nn (+ n 1)))) (check-sat) (pop)
(push) (assert (= op 3)) (assert (> a 0)) (assert (= supplied a)) (assert admit) (check-sat) (pop)
(push) (assert admit) (assert (= op 2)) (assert (or (distinct nb b) (distinct nn n) (distinct na 0))) (check-sat) (pop)
(push) (assert admit) (assert (= op 3)) (assert (or (distinct na a) (distinct nn n) (distinct nb 0))) (check-sat) (pop)
; Exact live release is admitted even after mint exhaustion.
(push) (assert bound) (assert (= n max64)) (assert (or (and (= op 2) (> a 0) (= supplied a)) (and (= op 3) (> b 0) (= supplied b)))) (assert (not admit)) (check-sat) (pop)
; Nonvacuity: actual admitted mint and release of both kinds.
(push) (assert admit) (assert (= op 0)) (assert (> n 1)) (assert (= na n)) (check-sat) (pop)
(push) (assert admit) (assert (= op 1)) (assert (> n 1)) (assert (= nb n)) (check-sat) (pop)
(push) (assert admit) (assert (= op 2)) (assert (= n max64)) (assert (= na 0)) (check-sat) (pop)
(push) (assert admit) (assert (= op 3)) (assert (= n max64)) (assert (= nb 0)) (check-sat) (pop)
