; Arbitrary finite N callers and M ordered queues: selected and arbitrary observer coordinates.
; Aggregate totals are finite sums; see accompanying proof of lifting, witness selection and tightness.
; Already-started callers, no new admissions/prechecks. Abstract atomic transitions, not runtime refinement.
(set-logic QF_LIA)
(declare-const A Int)
(declare-const K Int)
(declare-const C Int)
(declare-const N Int)
(declare-const M Int)
(declare-const B Int)
(declare-const a Int)
(declare-const b Int)
(declare-const l Int)
(declare-const k Int)
(declare-const L Int)
(declare-const H Int)
(declare-const Q Int)
(declare-const R Int)
(declare-const D Int)
(declare-const F Int)
(declare-const T Int)
(declare-const W Int)
(declare-const P Int)
(declare-const V Int)
(declare-const x Int)
(declare-const z Int)
(declare-const u Int)
(declare-const v Int)
(declare-const h Int)
(declare-const g Int)
(declare-const cur Int)
; B is the exact full cursor budget N*(M+1), a parameter in the linear obligations.
(assert (and (>= A 0) (> K 0) (> C 0) (> N 0) (> M 0) (>= B (+ M 1))
  (<= 0 a) (< a N) (<= 0 b) (< b N) (<= 0 l) (< l M) (<= 0 k) (< k M)
  (> L 0) (> H 0) (<= L K) (<= H K)
  (=> (= l k) (= L H)) (=> (distinct l k) (<= (+ L H) K))))
(define-fun valid ((Q Int) (R Int) (D Int) (F Int) (T Int) (W Int) (P Int) (V Int) (x Int) (z Int) (u Int) (v Int) (h Int) (g Int)) Bool
  (and (>= Q 0) (>= R 0) (>= D 0) (>= F 0) (>= T 0) (>= W 0) (>= P 0) (>= V 0) (>= x 0) (>= z 0) (>= u 0) (>= v 0) (>= h 0) (>= g 0)
    (<= Q K) (<= W C) (<= (+ R P) W) (<= V B)
    (= (+ Q R D F T) A)
    (<= x L) (<= z H) (<= u (+ M 1)) (<= v (+ M 1))
    (=> (= l k) (= x z)) (=> (= a b) (and (= u v) (= h g)))
    (<= x Q) (<= z Q) (<= h D) (<= g D)
    (<= (- (+ M 1) u) V) (<= (- (+ M 1) v) V)
    (=> (distinct l k) (<= (+ x z) Q))
    (=> (distinct a b) (and (<= (+ h g) D) (<= (- (* 2 (+ M 1)) u v) V)))
    (=> (> x 0) (and (<= u l) (<= v l)))
    (=> (> z 0) (and (<= u k) (<= v k)))
    (=> (= u (+ M 1)) (= h 0)) (=> (= v (+ M 1)) (= g 0))))
(define-fun rank ((Q Int) (R Int) (D Int) (F Int) (T Int) (W Int) (P Int) (V Int) (x Int) (z Int) (u Int) (v Int) (h Int) (g Int)) Int (+ (* 2 Q) R D W P V))
(assert (valid Q R D F T W P V x z u v h g))
(define-fun J () Int (rank Q R D F T W P V x z u v h g))
(define-fun Z () Int (ite (<= A K) A K))
(define-fun upper () Int (+ A Z (* 2 C) B))
; All eight enabled transitions preserve aggregate and arbitrary observed cursor/debt invariants.
(push) (assert (or (and (and (> x 0) (> P 0)) (not (valid (- Q 1) (+ R 1) D F T W (- P 1) V (- x 1) (ite (= l k) (- z 1) z) u v h g)))
    (and (and (> x 0) (= u l)) (not (valid (- Q 1) R (+ D 1) F T W P V (- x 1) (ite (= l k) (- z 1) z) u v (+ h 1) (ite (= a b) (+ g 1) g))))
    (and (> h 0) (not (valid Q R (- D 1) F (+ T 1) W P V x z u v (- h 1) (ite (= a b) (- g 1) g))))
    (and (> R 0) (not (valid Q (- R 1) D (+ F 1) T W P V x z u v h g)))
    (and (> P 0) (not (valid Q R D F T W (- P 1) V x z u v h g)))
    (and (> W (+ R P)) (not (valid Q R D F T (- W 1) P V x z u v h g)))
    (and (and (= u l) (= x 0)) (not (valid Q R D F T W P (- V 1) x z (+ u 1) (ite (= a b) (+ v 1) v) h g)))
    (and (and (= u M) (= h 0)) (not (valid Q R D F T W P (- V 1) x z (+ u 1) (ite (= a b) (+ v 1) v) h g))))) (check-sat) (pop)
; Rank decreases by exactly one, except claim by two.
(push) (assert (or (and (and (> x 0) (> P 0)) (not (= (rank (- Q 1) (+ R 1) D F T W (- P 1) V (- x 1) (ite (= l k) (- z 1) z) u v h g) (- J 2))))
    (and (and (> x 0) (= u l)) (not (= (rank (- Q 1) R (+ D 1) F T W P V (- x 1) (ite (= l k) (- z 1) z) u v (+ h 1) (ite (= a b) (+ g 1) g)) (- J 1))))
    (and (> h 0) (not (= (rank Q R (- D 1) F (+ T 1) W P V x z u v (- h 1) (ite (= a b) (- g 1) g)) (- J 1))))
    (and (> R 0) (not (= (rank Q (- R 1) D (+ F 1) T W P V x z u v h g) (- J 1))))
    (and (> P 0) (not (= (rank Q R D F T W (- P 1) V x z u v h g) (- J 1))))
    (and (> W (+ R P)) (not (= (rank Q R D F T (- W 1) P V x z u v h g) (- J 1))))
    (and (and (= u l) (= x 0)) (not (= (rank Q R D F T W P (- V 1) x z (+ u 1) (ite (= a b) (+ v 1) v) h g) (- J 1))))
    (and (and (= u M) (= h 0)) (not (= (rank Q R D F T W P (- V 1) x z (+ u 1) (ite (= a b) (+ v 1) v) h g) (- J 1)))))) (check-sat) (pop)
; Rank is nonnegative.
(push) (assert (< J 0)) (check-sat) (pop)
; Zero rank exactly means zero physical work and all cursor budget consumed.
(push) (assert (not (= (= J 0) (and (= Q 0) (= R 0) (= D 0) (= W 0) (= P 0) (= V 0))))) (check-sat) (pop)
(define-fun fence ((Q Int) (R Int) (D Int) (F Int) (T Int) (W Int) (P Int) (V Int) (x Int) (z Int) (u Int) (v Int) (h Int) (g Int) (oldu Int) (oldv Int) (oldQ Int) (oldP Int)) Bool
  (and (<= Q oldQ) (<= P oldP)
    (=> (= oldu (+ M 1)) (and (= u (+ M 1)) (= h 0)))
    (=> (= oldv (+ M 1)) (and (= v (+ M 1)) (= g 0)))))
; No new queue/precheck publication, and returned callers never regress or acquire debt.
(push) (assert (or (and (and (> x 0) (> P 0)) (not (fence (- Q 1) (+ R 1) D F T W (- P 1) V (- x 1) (ite (= l k) (- z 1) z) u v h g u v Q P)))
    (and (and (> x 0) (= u l)) (not (fence (- Q 1) R (+ D 1) F T W P V (- x 1) (ite (= l k) (- z 1) z) u v (+ h 1) (ite (= a b) (+ g 1) g) u v Q P)))
    (and (> h 0) (not (fence Q R (- D 1) F (+ T 1) W P V x z u v (- h 1) (ite (= a b) (- g 1) g) u v Q P)))
    (and (> R 0) (not (fence Q (- R 1) D (+ F 1) T W P V x z u v h g u v Q P)))
    (and (> P 0) (not (fence Q R D F T W (- P 1) V x z u v h g u v Q P)))
    (and (> W (+ R P)) (not (fence Q R D F T (- W 1) P V x z u v h g u v Q P)))
    (and (and (= u l) (= x 0)) (not (fence Q R D F T W P (- V 1) x z (+ u 1) (ite (= a b) (+ v 1) v) h g u v Q P)))
    (and (and (= u M) (= h 0)) (not (fence Q R D F T W P (- V 1) x z (+ u 1) (ite (= a b) (+ v 1) v) h g u v Q P))))) (check-sat) (pop)
; Bound over all valid states.
(push) (assert (> J upper)) (check-sat) (pop)
; Greedy maximizing vector has exact rank (construction in companion proof).
(push) (assert (not (= (+ (* 2 Z) (- A Z) (* 2 C) B) upper))) (check-sat) (pop)
; Queue progress: choose first occupied l and any caller; its current queue is empty if earlier.
(push) (assert (and (> x 0) (=> (< u l) (= cur 0)) (not (or (and (= u l) (> x 0)) (and (< u l) (< u M) (= cur 0)))))) (check-sat) (pop)
; Debt progress: choose positive debt owner; it cannot already have returned.
(push) (assert (and (> h 0) (= u (+ M 1)))) (check-sat) (pop)
; Cursor progress: queues/debts empty; choose unfinished caller and its current queue if any.
(push) (assert (and (= Q 0) (= D 0) (< u (+ M 1)) (=> (< u M) (= u l)) (not (or (and (= u l) (= x 0)) (and (= u M) (= h 0)))))) (check-sat) (pop)
; Remaining carrier progress when queue, debt and cursor budget are zero.
(push) (assert (and (= Q 0) (= D 0) (= V 0) (> J 0) (not (or (> R 0) (> P 0) (> W (+ R P)))))) (check-sat) (pop)
; Mutation: advance over nonempty current queue.
(push) (assert (and (= u l) (> x 0) (not (valid Q R D F T W P (- V 1) x z (+ u 1) (ite (= a b) (+ v 1) v) h g)))) (check-sat) (pop)
; Mutation: return with own receipt debt.
(push) (assert (and (= u M) (> h 0) (not (valid Q R D F T W P (- V 1) x z (+ u 1) (ite (= a b) (+ v 1) v) h g)))) (check-sat) (pop)
; Mutation: settle a different owner's debt without selected debt.
(push) (assert (and (= h 0) (> g 0) (distinct a b) (not (valid Q R (- D 1) F (+ T 1) W P V x z u v (- h 1) (ite (= a b) (- g 1) g))))) (check-sat) (pop)
; Mutation: claim without precheck.
(push) (assert (and (> x 0) (= P 0) (not (valid (- Q 1) (+ R 1) D F T W (- P 1) V (- x 1) (ite (= l k) (- z 1) z) u v h g)))) (check-sat) (pop)
; Nonvacuity: returned caller while sibling owns unsettled debt.
(push) (assert (and (distinct a b) (= u (+ M 1)) (> g 0))) (check-sat) (pop)
; Nonvacuity: returned callers while physical work remains.
(push) (assert (and (= u (+ M 1)) (= v (+ M 1)) (> R 0))) (check-sat) (pop)
