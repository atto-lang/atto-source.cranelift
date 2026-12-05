; V5 pilot: exact v4 serialized transition relation plus prefix-count coupling.
; A prefix array denotes the cardinality of one phase on [0,k).
; Pointwise recurrence at arbitrary k gives universal inductive closure,
; not an implementation, concurrency, liveness, or timing proof.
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

(declare-const waiting (Array Int Int))
(declare-const captured (Array Int Int))
(declare-const retired Int)
(declare-const k Int)
(define-fun prefix-valid ((j Int)) Bool (and (<= 0 j) (<= j n)))
(define-fun one ((p Int) (target Int)) Int (ite (= p target) 1 0))
(define-fun step ((p (Array Int Int)) (counts (Array Int Int)) (target Int) (j Int)) Bool
 (=> (valid j) (= (select counts (+ j 1)) (+ (select counts j) (one (select p j) target)))))
(define-fun delta ((target Int) (j Int)) Int
 (ite (and (or admit capture release) (> j idx))
      (- (one (select phase2 idx) target) (one (select phase idx) target)) 0))
(define-fun w2 ((j Int)) Int (+ (select waiting j) (delta 1 j)))
(define-fun c2 ((j Int)) Int (+ (select captured j) (delta 2 j)))
(define-fun retired2 () Int (ite release (+ retired 1) retired))
; Initialization: all-zero phase/prefix values at arbitrary neighboring indices.
(push)
(assert (>= n 0))
(assert (= (select phase k) 0))
(assert (= (select waiting k) 0))
(assert (= (select waiting (+ k 1)) 0))
(assert (= (select captured k) 0))
(assert (= (select captured (+ k 1)) 0))
(assert (not (and (step phase waiting 1 k) (step phase captured 2 k))))
(check-sat)(pop)
; Pre-invariant premises are only the arbitrary recurrence and endpoints.
(assert (and (>= n 0) (<= 0 issued) (<= issued bound) (>= retired 0)))
(assert (local phase tickets issued idx))
(assert (local phase tickets issued a))
(assert (local phase tickets issued b))
(assert (unique phase tickets a b))
(assert (= (select waiting 0) 0))
(assert (= (select captured 0) 0))
(assert (step phase waiting 1 k))
(assert (step phase captured 2 k))
(assert (= (+ (select waiting n) (select captured n)) (- issued retired)))
; 2-3: preserve each local recurrence for any valid k.
(push)(assert (valid k))(assert (not (= (w2 (+ k 1)) (+ (w2 k) (one (select phase2 k) 1)))))(check-sat)(pop)
(push)(assert (valid k))(assert (not (= (c2 (+ k 1)) (+ (c2 k) (one (select phase2 k) 2)))))(check-sat)(pop)
; 4: preserve zero endpoints.
(push)(assert (or (distinct (w2 0) 0) (distinct (c2 0) 0)))(check-sat)(pop)
; 5: cumulative issued-minus-retired conservation at arbitrary capacity.
(push)(assert (distinct (+ (w2 n) (c2 n)) (- issued2 retired2)))(check-sat)(pop)
; 6-8: individual endpoint deltas.
(push)(assert admit)(assert (or (distinct (w2 n) (+ (select waiting n) 1)) (distinct (c2 n) (select captured n))))(check-sat)(pop)
(push)(assert capture)(assert (or (distinct (w2 n) (- (select waiting n) 1)) (distinct (c2 n) (+ (select captured n) 1))))(check-sat)(pop)
(push)(assert release)(assert (or (distinct (w2 n) (select waiting n)) (distinct (c2 n) (- (select captured n) 1))))(check-sat)(pop)
; 9: invalid or rejected operations cannot alter any prefix.
(push)(assert (not accepted))(assert (or (distinct (w2 k) (select waiting k)) (distinct (c2 k) (select captured k)) (distinct retired2 retired)))(check-sat)(pop)
; 10-11: retain the v4 identity induction.
(push)(assert (not (local phase2 ticket2 issued2 a)))(check-sat)(pop)
(push)(assert (not (unique phase2 ticket2 a b)))(check-sat)(pop)
; 12-15: satisfiable operation witnesses (not reachability proofs).
(push)(assert admit)(assert (> n 1000000))(check-sat)(pop)
(push)(assert capture)(assert closing)(check-sat)(pop)
(push)(assert release)(assert closing)(check-sat)(pop)
(push)(assert close)(assert (= n 0))(check-sat)(pop)
; 16-18: deliberately broken counters must expose violations.
(push)(assert admit)(assert (distinct (+ (select waiting n) (c2 n)) (- issued2 retired2)))(check-sat)(pop)
(push)(assert capture)(assert (distinct (+ (w2 n) (select captured n)) (- issued2 retired2)))(check-sat)(pop)
(push)(assert release)(assert (distinct (+ (w2 n) (c2 n)) (- issued2 retired)))(check-sat)(pop)
