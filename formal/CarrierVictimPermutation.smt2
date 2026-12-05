; Advisory carrier ranking arithmetic, shared by Rust and Cranelift.
; A nonempty tier has n <= 511 peers and a normalized Euclidean rotation r.
; This is a mathematical abstraction, not a proof of Vec construction or scheduling.
(set-logic QF_LIA)
(declare-const n Int)
(declare-const r Int)
(declare-const a Int)
(declare-const b Int)
(declare-const t Int)
(declare-const rotation Int)
(define-fun valid () Bool (and (<= 1 n) (<= n 511) (<= 0 r) (< r n) (<= 0 a) (< a n) (<= 0 b) (< b n) (<= 0 t) (<= t n)))
(define-fun cycle ((k Int)) Int (ite (< (+ r k) n) (+ r k) (- (+ r k) n)))
(define-fun skip ((k Int)) Int (ite (< k t) k (+ k 1)))
; Range and injectivity imply permutation of each finite tier.
(push) (assert (and valid (or (< (cycle a) 0) (>= (cycle a) n)))) (check-sat) (pop)
(push) (assert (and valid (distinct a b) (= (cycle a) (cycle b)))) (check-sat) (pop)
; Global rank mapping must stay in range and avoid the thief.
(push) (assert (and valid (or (< (skip (cycle a)) 0) (> (skip (cycle a)) n) (= (skip (cycle a)) t)))) (check-sat) (pop)
(push) (assert (and valid (distinct a b) (= (skip (cycle a)) (skip (cycle b))))) (check-sat) (pop)
; Inverse mapping reaches every peer for any fixed rotation.
(declare-const peer Int)
(define-fun compressed () Int (ite (< peer t) peer (- peer 1)))
(define-fun inverse () Int (ite (>= compressed r) (- compressed r) (+ (- compressed r) n)))
(push) (assert (and valid (<= 0 peer) (<= peer n) (distinct peer t) (or (< inverse 0) (>= inverse n) (distinct (skip (cycle inverse)) peer)))) (check-sat) (pop)
; Widened i32 rotation plus rank fits i64 for the entire admitted population.
(push) (assert (and valid (<= (- 2147483648) rotation) (<= rotation 2147483647) (or (< (+ rotation a) (- 9223372036854775808)) (> (+ rotation a) 9223372036854775807)))) (check-sat) (pop)
; Mutant controls: omitting wrap or thief skip is observably wrong.
(push) (assert (and valid (>= (+ r a) n))) (check-sat) (pop)
(push) (assert (and valid (= (cycle a) t))) (check-sat) (pop)
; Positive control: largest group and a negative signed rotation are admitted.
(push) (assert (and valid (= n 511) (= rotation (- 2147483648)) (= a 510) (= t 511))) (check-sat) (pop)
