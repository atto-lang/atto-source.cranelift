; Abstract sequential append/ACK capacity: no transport or compiler claim.
(set-logic QF_LIA)
(declare-const cap Int)
(declare-const produced Int)
(declare-const sent Int)
(declare-const ack Int)
(declare-const newer Int)
(declare-const count Int)
(assert (and (<= 1 cap) (<= cap 2097152) (<= 0 ack) (<= ack newer) (<= newer sent) (<= sent produced) (<= produced 2147483647) (<= (- produced ack) cap) (<= 1 count) (<= count 65536)))
; Admission before an ACK implies admission after a valid ACK.
(push) (assert (<= count (- cap (- produced ack)))) (assert (> count (- cap (- produced newer)))) (check-sat) (pop)
; Admitted append preserves bounded unacknowledged bytes.
(push) (assert (<= count (- cap (- produced newer)))) (assert (> (- (+ produced count) newer) cap)) (check-sat) (pop)
; ACK cannot increase unacknowledged bytes.
(push) (assert (> (- produced newer) (- produced ack))) (check-sat) (pop)
; Fixed smoke case: two bytes rejected before ACK at offset 2.
(push) (assert (= cap 4)) (assert (= produced 3)) (assert (= sent 3)) (assert (= ack 0)) (assert (= newer 2)) (assert (= count 2)) (assert (<= count (- cap (- produced ack)))) (check-sat) (pop)
; Same append must be admitted after ACK.
(push) (assert (= cap 4)) (assert (= produced 3)) (assert (= sent 3)) (assert (= ack 0)) (assert (= newer 2)) (assert (= count 2)) (assert (> count (- cap (- produced newer)))) (check-sat) (pop)
; Nonvacuity: fixed case is feasible and ACK enables the append.
(push) (assert (= cap 4)) (assert (= produced 3)) (assert (= sent 3)) (assert (= ack 0)) (assert (= newer 2)) (assert (= count 2)) (assert (> count (- cap (- produced ack)))) (assert (<= count (- cap (- produced newer)))) (check-sat) (pop)
; Control: without extra capacity, an append can exceed the window.
(push) (assert (> (- (+ produced count) newer) cap)) (check-sat) (pop)
