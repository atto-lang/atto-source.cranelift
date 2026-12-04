; Sequential logical replay-window model, not Atto lowering or concurrent storage.
; Equal mathematical remainders imply an integer multiple of capacity. This
; is the standard quotient/remainder identity, not an implementation proof.
(set-logic QF_NIA)
(set-option :timeout 10000)
(declare-const cap Int)
(declare-const f Int)
(declare-const a Int)
(declare-const s Int)
(declare-const p Int)
(declare-const n Int)
(declare-const x Int)
(declare-const y Int)
(declare-const k Int)
(define-fun end () Int (+ p n))
(define-fun floor-next () Int (ite (> (- end f) cap) (- end cap) f))
(define-fun invariant () Bool
  (and (<= 1 cap) (<= cap 2097152) (<= 0 f) (<= f a) (<= a s)
       (<= s p) (<= p 2147483647) (<= (- p f) cap)))
(define-fun admitted () Bool
  (and invariant (<= 1 n) (<= n 65536) (<= end 2147483647)
       (<= n (- cap (- p a)))))
; All offsets remain ordered and within the logical window after append.
(push) (assert admitted)
(assert (not (and (<= f floor-next) (<= floor-next a) (<= a s)
  (<= s end) (<= (- end floor-next) cap) (<= end 2147483647))))
(check-sat) (pop)
; Distinct retained positions cannot share a ring slot before append.
(push) (assert invariant) (assert (and (<= f x) (< x y) (< y p)))
(assert (= (- y x) (* cap k))) (check-sat) (pop)
; Distinct positions in the new retained window cannot share a ring slot.
(push) (assert admitted) (assert (and (<= floor-next x) (< x y) (< y end)))
(assert (= (- y x) (* cap k))) (check-sat) (pop)
; New writes never alias an existing unacknowledged byte.
(push) (assert admitted) (assert (and (<= a x) (< x p) (<= p y) (< y end)))
(assert (= (- y x) (* cap k))) (check-sat) (pop)
; New writes also cannot alias each other.
(push) (assert admitted) (assert (and (<= p x) (< x y) (< y end)))
(assert (= (- y x) (* cap k))) (check-sat) (pop)
; Any overwritten older retained byte must have been acknowledged and expired.
(push) (assert admitted) (assert (and (<= f x) (< x p) (<= p y) (< y end)))
(assert (= (- y x) (* cap k)))
(assert (or (>= x a) (>= x floor-next))) (check-sat) (pop)
; Witness: a full wrap overwrites only a byte below ACK and the new floor.
(push) (assert admitted) (assert (and (= cap 4) (= f 0) (= a 2) (= s 4)
 (= p 4) (= n 2) (= x 0) (= y 4) (= k 1) (< x floor-next) (< x a)))
(check-sat) (pop)
; Witness: capacity guard removal allows overwrite of an unacknowledged byte.
(push) (assert invariant) (assert (and (= cap 4) (= f 0) (= a 0) (= s 4)
 (= p 4) (= n 1) (= x 0) (= y 4) (= k 1)))
(assert (not admitted)) (check-sat) (pop)
; Witness: including the exclusive end creates an alias at exactly capacity.
(push) (assert invariant) (assert (and (= cap 4) (= f 0) (= p 4)
 (= x f) (= y p) (= k 1))) (check-sat) (pop)
