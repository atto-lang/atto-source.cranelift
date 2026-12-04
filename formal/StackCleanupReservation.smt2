; Backend-neutral stack reservation arithmetic over unsigned 64-bit quantities.
; Padding is supplied by a separately checked alignment calculation.
; Arithmetic proof only, not compiler lowering, allocation absence or concurrency.
(set-logic QF_LIA)
(define-fun modulus () Int 18446744073709551616)
(define-fun max64 () Int (- modulus 1))
(define-fun u64 ((x Int)) Bool (and (<= 0 x) (<= x max64)))
(declare-const cursor Int)
(declare-const capacity Int)
(declare-const pad Int)
(declare-const size Int)
(declare-const prior_start Int)
(declare-const prior_end Int)
(define-fun valid () Bool (and (u64 cursor) (u64 capacity) (u64 pad) (u64 size) (<= cursor capacity) (> size 0)))
(define-fun start () Int (+ cursor pad))
(define-fun end () Int (+ start size))
(define-fun admit () Bool (and valid (<= pad (- capacity cursor)) (<= size (- capacity cursor pad))))
; Subtraction-based guard exactly agrees with mathematical capacity check.
(push) (assert (xor admit (and valid (<= end capacity)))) (check-sat) (pop)
; Both additions remain in range and the reservation is positive.
(push) (assert admit) (assert (not (u64 start))) (check-sat) (pop)
(push) (assert admit) (assert (not (u64 end))) (check-sat) (pop)
(push) (assert admit) (assert (or (< start cursor) (<= end start) (> end capacity))) (check-sat) (pop)
; Prior live/retained ranges below the cursor cannot overlap the new interval.
(push) (assert admit) (assert (and (<= 0 prior_start) (< prior_start prior_end) (<= prior_end cursor))) (assert (and (< prior_start end) (< start prior_end))) (check-sat) (pop)
; Example fixed alignment (16 bytes): minimal nonnegative padding is unique.
(declare-const other_pad Int)
(push) (assert valid) (assert (and (<= 0 pad) (< pad 16) (= (mod start 16) 0))) (assert (and (<= 0 other_pad) (< other_pad 16) (= (mod (+ cursor other_pad) 16) 0) (distinct other_pad pad))) (check-sat) (pop)
; SAT controls: exact capacity; padding wrap; size wrap; forgotten retained range.
(push) (assert admit) (assert (= end capacity)) (check-sat) (pop)
(push) (assert valid) (assert (> start max64)) (assert (not admit)) (check-sat) (pop)
(push) (assert valid) (assert (u64 start)) (assert (> end max64)) (assert (<= (mod end modulus) capacity)) (assert (not admit)) (check-sat) (pop)
(push) (assert admit) (assert (= prior_start start)) (assert (= prior_end end)) (assert (> prior_end cursor)) (check-sat) (pop)
