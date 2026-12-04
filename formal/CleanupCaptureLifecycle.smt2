; Inductive abstract cleanup capture ledger, arbitrary finite capture count.
; Sequential, successful atomic moves; failure between moves, not inside a move.
; No implementation, actual destructor, reentrancy, frame placement or guest proof.
(set-logic QF_LIA)
(declare-const n Int)
(declare-const k Int) ; number of captures ever moved
(declare-const l Int) ; live destination prefix
(declare-const p Int) ; 0 building, 1 committed, 2 draining, 3 finished
(declare-const published Bool) ; historical publication flag
(declare-const op Int) ; 0 move, 1 publish, 2 abort, 3 close, 4 drop, 5 finish
(declare-const i Int) ; arbitrary capture index
(define-fun invariant ((a Int) (b Int) (q Int) (pub Bool)) Bool
  (and (<= 0 b) (<= b a) (<= a n) (<= 0 q) (<= q 3)
    (=> (= q 0) (and (= a b) (not pub)))
    (=> (= q 1) (and (= a n) (= b n) pub))
    (=> pub (= a n)) (=> (= q 3) (= b 0))))
(define-fun allowed () Bool
  (or (and (= op 0) (= p 0) (< k n))
      (and (= op 1) (= p 0) (= k n))
      (and (= op 2) (= p 0))
      (and (= op 3) (= p 1))
      (and (= op 4) (= p 2) (> l 0))
      (and (= op 5) (= p 2) (= l 0))))
(define-fun nk () Int (ite (= op 0) (+ k 1) k))
(define-fun nl () Int (ite (= op 0) (+ l 1) (ite (= op 4) (- l 1) l)))
(define-fun np () Int (ite (= op 1) 1 (ite (or (= op 2) (= op 3)) 2 (ite (= op 5) 3 p))))
(define-fun npublication () Bool (or published (= op 1)))
; Ownership of an arbitrary index: source=0, destination=1, destroyed=2.
(define-fun owner ((a Int) (b Int)) Int (ite (>= i a) 0 (ite (< i b) 1 2)))
(assert (>= n 0))
; Base case, any nonnegative capture count.
(push) (assert (not (invariant 0 0 0 false))) (check-sat) (pop)
(assert (invariant k l p published))
; Induction: every admitted transition preserves the ledger invariant.
(push) (assert allowed) (assert (not (invariant nk nl np npublication))) (check-sat) (pop)
(assert (and (<= 0 i) (< i n)))
; A move transfers just the next source capture; a drop destroys just the last live capture.
(push) (assert allowed) (assert (= op 0)) (assert (not (= (owner nk nl) (ite (= i k) 1 (owner k l))))) (check-sat) (pop)
(push) (assert allowed) (assert (= op 4)) (assert (not (= (owner nk nl) (ite (= i (- l 1)) 2 (owner k l))))) (check-sat) (pop)
; Destroyed captures never resurrect; previously moved captures never return to source.
(push) (assert allowed) (assert (and (= (owner k l) 2) (distinct (owner nk nl) 2))) (check-sat) (pop)
(push) (assert allowed) (assert (and (distinct (owner k l) 0) (= (owner nk nl) 0))) (check-sat) (pop)
; Publication requires all captures initialized; retirement requires no live captures.
(push) (assert allowed) (assert (and (not published) npublication (distinct nl n))) (check-sat) (pop)
(push) (assert allowed) (assert (= np 3)) (assert (= (owner nk nl) 1)) (check-sat) (pop)
; Mutation controls: publishing partial state; dropping source; refund while live; rebuilding after rollback.
(push) (assert (= p 0)) (assert (< k n)) (assert (not (invariant k l 1 true))) (check-sat) (pop)
(push) (assert (= p 2)) (assert (= l 0)) (assert (not (invariant k (- l 1) p published))) (check-sat) (pop)
(push) (assert (= p 2)) (assert (> l 0)) (assert (not (invariant k l 3 published))) (check-sat) (pop)
(push) (assert (= p 2)) (assert (not published)) (assert (< l k)) (assert (< k n)) (assert (= i l)) (assert (= (owner k l) 2)) (assert (= (owner (+ k 1) (+ k 1)) 1)) (check-sat) (pop)
