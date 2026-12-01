; Mathematical integer bounds of canonical moving_average.atto (82383c52ee509a95df805c33d498d3dc2f4b6a7c).
; Does not prove FIFO provenance or compiler lowering.
(set-logic QF_LIA)
(declare-const count Int)
(declare-const sum Int)
(declare-const sample Int)
(declare-const oldest Int)
(define-fun sampleOk ((x Int)) Bool (and (<= (- 32768) x) (<= x 32767)))
(define-fun sumOk ((n Int) (s Int)) Bool (and (<= (* (- 32768) n) s) (<= s (* 32767 n))))
(define-fun valid () Bool (and (<= 0 count) (<= count 65536) (sumOk count sum)))
(define-fun remaining () Int (- sum oldest))
(assert (and valid (sampleOk sample) (sampleOk oldest)))
; Append preserves bounded rolling sum.
(push)
(assert (< count 65536))(assert (not (sumOk (+ count 1) (+ sum sample))))(check-sat)
(pop)
; Replace preserves bounded sum when remaining samples have valid aggregate.
(push)
(assert (> count 0))(assert (sumOk (- count 1) remaining))
(assert (not (sumOk count (+ remaining sample))))(check-sat)
(pop)
; Valid aggregate and intermediate subtraction are within signed 64-bit bounds.
(push)
(assert (or (< remaining (- 9223372036854775808)) (> remaining 9223372036854775807)))(check-sat)
(pop)
; Valid magnitude is at most 2147483648, even at negative boundary.
(push)
(assert (or (< sum (- 2147483648)) (> sum 2147483648)))(check-sat)
(pop)
; Invalid sentinel cannot equal a valid aggregate.
(push)
(assert (= sum (- 9223372036854775807)))(check-sat)
(pop)
; Boundary and feasible replace control.
(push)
(assert (= count 65536))(assert (= sum (- 2147483648)))(check-sat)
(pop)
(push)
(assert (= count 1))(assert (= sum oldest))(assert (sumOk (- count 1) remaining))(check-sat)
(pop)
