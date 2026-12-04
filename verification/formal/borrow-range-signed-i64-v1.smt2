; Independent mathematical model of the reviewed core borrow_ranges.atto
; scalar decisions. All guest arguments are signed i64; oracle endpoints use
; mathematical integers. Arithmetic is checked only on reachable source paths.
; No loan identity, concurrency, compiler lowering or native allocation proof.
(set-logic QF_LIA)
(define-fun i64 ((v Int)) Bool (and (<= (- 9223372036854775808) v) (<= v 9223372036854775807)))
(declare-const n Int)
(declare-const a Int)
(declare-const x Int)
(declare-const b Int)
(declare-const y Int)
(declare-const readers Int)
(declare-const cap Int)
(declare-const queued Int)
(declare-const writer Bool)
(declare-const live Bool)
(assert (and (i64 n) (i64 a) (i64 x) (i64 b) (i64 y) (i64 readers) (i64 cap) (i64 queued)))
(define-fun prefix ((n Int) (s Int) (l Int)) Bool (and (>= n 0) (>= s 0) (>= l 0) (<= s n)))
(define-fun fits ((n Int) (s Int) (l Int)) Bool (and (prefix n s l) (<= l (- n s))))
(define-fun oracle ((n Int) (s Int) (l Int)) Bool (and (>= n 0) (>= s 0) (>= l 0) (<= (+ s l) n)))
(define-fun both () Bool (and (fits n a x) (fits n b y)))
(define-fun nonempty () Bool (and (> x 0) (> y 0)))
(define-fun overlap ((n Int) (a Int) (x Int) (b Int) (y Int)) Bool
  (or (not (and (fits n a x) (fits n b y)))
      (and (> x 0) (> y 0) (ite (<= a b) (< (- b a) x) (< (- a b) y)))))
(define-fun ov () Bool (overlap n a x b y))
(define-fun oracle-ov () Bool
  (or (not (and (oracle n a x) (oracle n b y)))
      (and nonempty (< a (+ b y)) (< b (+ a x)))))
(define-fun split () Bool (and both (not ov)))
(define-fun read-ok () Bool (and (<= 1 cap) (<= cap 1024) (<= 0 readers) (< readers cap) (not writer) (= queued 0)))
(define-fun write-ok () Bool (and (= readers 0) (not writer)))
(define-fun move-ok () Bool (and live write-ok))
; 1. Source range decision equals mathematical endpoint oracle.
(push) (assert (xor (fits n a x) (oracle n a x))) (check-sat) (pop)
; 2. Subtraction reached only after prefix guards cannot overflow.
(push) (assert (prefix n a x)) (assert (not (i64 (- n a)))) (check-sat) (pop)
; 3. Conservative overlap agrees with the independent interval oracle.
(push) (assert (xor ov oracle-ov)) (check-sat) (pop)
; 4. Selected subtraction is nonnegative and fits i64.
(push) (assert both) (assert nonempty)
(assert (not (and (>= (ite (<= a b) (- b a) (- a b)) 0)
                  (i64 (ite (<= a b) (- b a) (- a b)))))) (check-sat) (pop)
; 5. Split admitted iff both endpoints valid and intervals disjoint.
(push) (assert (xor split (and (oracle n a x) (oracle n b y) (not oracle-ov)))) (check-sat) (pop)
; 6. Overlap is symmetric.
(push) (assert (xor ov (overlap n b y a x))) (check-sat) (pop)
; 7. Valid empty intervals never overlap.
(push) (assert both) (assert (or (= x 0) (= y 0))) (assert ov) (check-sat) (pop)
; 8. Reader admission guarantees one increment remains bounded, no writer.
(push) (assert read-ok)
(assert (not (and (i64 (+ readers 1)) (<= 1 (+ readers 1)) (<= (+ readers 1) cap) (<= cap 1024) (not writer))))
(check-sat) (pop)
; 9. Move permission implies live and quiescent, write and read admission cannot coexist
;    with a held writer. These are local predicates, NOT a lock/atomic protocol.
(push) (assert (or (and move-ok (or (not live) (distinct readers 0) writer)) (and writer (or read-ok write-ok)))) (check-sat) (pop)
; 10. A queued writer blocks new readers.
(push) (assert read-ok) (assert (distinct queued 0)) (check-sat) (pop)
; 11. Negative control: changing <= to < rejects an exact end.
(push) (assert (= n 1)) (assert (= a 0)) (assert (= x 1))
(assert (fits n a x)) (assert (not (< x (- n a)))) (check-sat) (pop)
; 12. Negative control: closed interval comparison rejects adjacency.
(push) (assert (= n 2)) (assert (= a 0)) (assert (= x 1)) (assert (= b 1)) (assert (= y 1))
(assert split) (assert (<= (- b a) x)) (check-sat) (pop)
; 13. Negative control: computing a raw signed endpoint can overflow.
(push) (assert (= a 9223372036854775807)) (assert (= x 1))
(assert (not (i64 (+ a x)))) (check-sat) (pop)
; 14. Negative control: dropping queued-writer guard permits barging.
(push) (assert (= readers 0)) (assert (= cap 1)) (assert (= queued 1)) (assert (not writer))
(assert (not read-ok)) (assert (and (<= 1 cap) (<= cap 1024) (<= 0 readers) (< readers cap) (not writer)))
(check-sat) (pop)
