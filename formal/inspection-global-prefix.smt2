; Arbitrary finite slot table, prefix-cardinality induction over mathematical integers.
; Atomic authorized transitions; identity authentication and JVM refinement are separate.
(set-logic QF_AUFLIA)
(declare-const N Int)
(declare-const C Int)
(declare-const a Int)
(declare-const i Int)
(declare-const debt Int)
(declare-const op Int)
(declare-const p (Array Int Int))
(declare-fun F (Int) Int)
(define-fun charge ((s Int)) Int (ite (and (<= 1 s) (<= s 3)) 1 0))
(define-fun valid ((s Int)) Bool (and (<= 0 s) (<= s 4)))
; 0 admit, 1 start, 2 revoke, 3 retire, 4 denied/no-op.
(define-fun old () Int (select p a))
(define-fun next () Int (ite (= op 0) 1 (ite (= op 1) 2 (ite (= op 2) 3 (ite (= op 3) 4 old)))))
(define-fun delta () Int (- (charge next) (charge old)))
(define-fun pn () (Array Int Int) (store p a next))
(define-fun Fn ((k Int)) Int (+ (F k) (ite (< a k) delta 0)))
(define-fun dn () Int (+ debt delta))
(define-fun local ((j Int)) Bool (and (valid (select p j)) (= (F (+ j 1)) (+ (F j) (charge (select p j))))))
(define-fun pre () Bool
  (and (> N 0) (> C 0) (<= 0 a) (< a N) (<= 0 i) (< i N)
       (<= 0 debt) (<= debt C) (= (F 0) 0) (= (F N) debt)
       (local i) (local a) (<= 0 (F a)) (<= (F (+ a 1)) debt)
       (or (and (= op 0) (or (= old 0) (= old 4)) (< debt C))
           (and (= op 1) (= old 1)) (and (= op 2) (= old 1))
           (and (= op 3) (= (charge old) 1)) (= op 4))))
; Initialization at an arbitrary adjacent pair of prefix indices.
(push) (assert (= (select p i) 0)) (assert (= (F i) 0)) (assert (= (F (+ i 1)) 0)) (assert (not (local i))) (check-sat) (pop)
; Local recurrence and phase validity preserved at every arbitrary observer.
(push) (assert pre) (assert (not (and (valid (select pn i)) (= (Fn (+ i 1)) (+ (Fn i) (charge (select pn i))))))) (check-sat) (pop)
; Prefix endpoints and capacity preserved.
(push) (assert pre) (assert (or (distinct (Fn 0) 0) (distinct (Fn N) dn) (< dn 0) (> dn C))) (check-sat) (pop)
; Other entries do not change; denied operation stutters.
(push) (assert pre) (assert (distinct i a)) (assert (distinct (select pn i) (select p i))) (check-sat) (pop)
(push) (assert pre) (assert (= op 4)) (assert (or (distinct pn p) (distinct dn debt) (distinct (Fn i) (F i)))) (check-sat) (pop)
; Revocation retains debt; retirement returns exactly one credit; no duplicate.
(push) (assert pre) (assert (= op 2)) (assert (distinct dn debt)) (check-sat) (pop)
(push) (assert pre) (assert (= op 3)) (assert (distinct dn (- debt 1))) (check-sat) (pop)
(push) (assert pre) (assert (= op 3)) (assert (= old 4)) (check-sat) (pop)
; Covers: nonzero unrelated debt at retirement, admission at boundary, observer differs.
(push) (assert pre) (assert (= op 3)) (assert (> debt 1)) (check-sat) (pop)
(push) (assert pre) (assert (= op 0)) (assert (= dn C)) (check-sat) (pop)
(push) (assert pre) (assert (= op 2)) (assert (distinct i a)) (check-sat) (pop)
; Mutants: omit prefix update, shift wrong side of index, early refund,
; double retirement refund, modify unrelated slot.
(push) (assert pre) (assert (= op 0)) (assert (= i a)) (assert (distinct (F (+ i 1)) (+ (F i) (charge (select pn i))))) (check-sat) (pop)
(push) (assert pre) (assert (= op 0)) (assert (= a 0)) (assert (distinct (+ (F 0) delta) 0)) (check-sat) (pop)
(push) (assert pre) (assert (= op 2)) (assert (distinct (Fn N) (- dn 1))) (check-sat) (pop)
(push) (assert pre) (assert (= op 3)) (assert (distinct (Fn N) (- dn 1))) (check-sat) (pop)
(push) (assert pre) (assert (distinct i a)) (assert (distinct (select p i) 4)) (assert (distinct (select (store pn i 4) i) (select p i))) (check-sat) (pop)
