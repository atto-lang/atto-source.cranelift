; Parametric array refinement of the v2 three-slot identity policy.
; For arbitrary finite N, prove local closure for an arbitrary index a,
; and pairwise uniqueness for arbitrary distinct a,b. Only preconditions
; at a,b and the selected index are needed (universal generalization).
; No global cardinality/sum theorem, parallel memory model, or liveness claim.
(set-logic QF_AUFLIA)
(define-fun bound () Int 18446744073709551615)
(declare-const n Int)
(declare-const phase (Array Int Int))
(declare-const tickets (Array Int Int))
(declare-const issued Int)
(declare-const closing Bool)
(declare-const op Int)
(declare-const idx Int)
(declare-const a Int)
(declare-const b Int)
(declare-const presented Int)
(define-fun valid ((i Int)) Bool (and (<= 0 i) (< i n)))
(define-fun local ((p (Array Int Int)) (t (Array Int Int)) (u Int) (i Int)) Bool
 (=> (valid i) (and (<= 0 (select p i)) (<= (select p i) 2)
  (ite (= (select p i) 0) (= (select t i) 0)
    (and (> (select t i) 0) (<= (select t i) u))))))
(define-fun unique ((p (Array Int Int)) (t (Array Int Int)) (i Int) (j Int)) Bool
 (=> (and (valid i) (valid j) (distinct i j) (> (select p i) 0) (> (select p j) 0))
     (distinct (select t i) (select t j))))
(define-fun admit () Bool (and (= op 0) (valid idx) (not closing) (= (select phase idx) 0) (< issued bound)))
(define-fun capture () Bool (and (= op 1) (valid idx) (= (select phase idx) 1) (= presented (select tickets idx))))
(define-fun release () Bool (and (= op 2) (valid idx) (= (select phase idx) 2) (= presented (select tickets idx))))
(define-fun close () Bool (and (= op 3) (not closing)))
(define-fun accepted () Bool (or admit capture release close))
(define-fun phase2 () (Array Int Int)
 (ite admit (store phase idx 1) (ite capture (store phase idx 2) (ite release (store phase idx 0) phase))))
(define-fun ticket2 () (Array Int Int)
 (ite admit (store tickets idx (+ issued 1)) (ite release (store tickets idx 0) tickets)))
(define-fun issued2 () Int (ite admit (+ issued 1) issued))
(define-fun closing2 () Bool (or closing close))
; 1: zero initialization at arbitrary a,b implies local and pair invariants.
; Pointwise formulation also works in Z3 4.8.12's QF_AUFLIA fragment.
(push)(assert (>= n 0))(assert (= (select phase a) 0))(assert (= (select tickets a) 0))(assert (= (select phase b) 0))(assert (= (select tickets b) 0))(assert (not (and (local phase tickets 0 a) (local phase tickets 0 b) (unique phase tickets a b))))(check-sat)(pop)
(assert (and (>= n 0) (<= 0 issued) (<= issued bound)))
(assert (local phase tickets issued a))
(assert (local phase tickets issued b))
(assert (local phase tickets issued idx))
(assert (unique phase tickets a b))
; 2 local induction and high-water bounds, 3 pairwise identity induction.
(push)(assert (not (and (local phase2 ticket2 issued2 a) (<= 0 issued2) (<= issued2 bound))))(check-sat)(pop)
(push)(assert (not (unique phase2 ticket2 a b)))(check-sat)(pop)
; 4 rejected transitions stutter on the entire maps.
(push)(assert (not accepted))(assert (or (distinct phase2 phase) (distinct ticket2 tickets) (distinct issued2 issued) (distinct closing2 closing)))(check-sat)(pop)
; 5 untouched slot frame condition.
(push)(assert (distinct a idx))(assert (or (distinct (select phase2 a) (select phase a)) (distinct (select ticket2 a) (select tickets a))))(check-sat)(pop)
; 6-9 authenticate exact ticket, slot bounds and captured state.
(push)(assert (distinct presented (select tickets idx)))(assert release)(check-sat)(pop)
(push)(assert (distinct presented (select tickets idx)))(assert capture)(check-sat)(pop)
(push)(assert (not (valid idx)))(assert (or admit capture release))(check-sat)(pop)
(push)(assert (= (select phase idx) 0))(assert release)(check-sat)(pop)
; 10-15 closing, exhaustion, monotonic high-water, fresh admission, capture and return.
(push)(assert closing)(assert admit)(check-sat)(pop)
(push)(assert (= issued bound))(assert admit)(check-sat)(pop)
(push)(assert admit)(assert (<= issued2 issued))(check-sat)(pop)
(push)(assert admit)(assert (<= (select ticket2 idx) issued))(check-sat)(pop)
(push)(assert capture)(assert (or (distinct (select phase2 idx) 2) (distinct (select ticket2 idx) presented)))(check-sat)(pop)
(push)(assert release)(assert (or (distinct (select phase2 idx) 0) (distinct (select ticket2 idx) 0)))(check-sat)(pop)
; 16-21 satisfiable invariant-state witnesses, not reachability.
(push)(assert admit)(assert (> n 1000000))(check-sat)(pop)
(push)(assert capture)(assert closing)(check-sat)(pop)
(push)(assert release)(assert closing)(check-sat)(pop)
(push)(assert (= issued bound))(assert release)(check-sat)(pop)
(push)(assert (= n 0))(assert close)(check-sat)(pop)
(push)(assert (valid a))(assert (valid b))(assert (distinct a b))(assert (= (select phase a) 2))(assert (= (select phase b) 2))(check-sat)(pop)
