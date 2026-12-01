; Canonical DSP fixture blob 82383c52ee509a95df805c33d498d3dc2f4b6a7c.
; Mathematical integer refinement of the comparison used in greedy quotient.
; No backend machine-code or parser refinement claim.
(set-logic QF_NIA)
(declare-const count Int)
(declare-const target Int)
(declare-const remainder Int)
(declare-const candidate Int)
(define-fun magnitude () Int (+ (* target count) remainder))
(assert (and (<= 1 count) (<= count 65536)
             (<= 0 target) (<= target 32768)
             (<= 0 remainder) (< remainder count)
             (<= magnitude (* count 32768))
             (<= 0 candidate) (<= candidate 65535)))
; Both directions of the mathematical quotient-decision equivalence.
(push)
(assert (<= candidate target))
(assert (> (* candidate count) magnitude))(check-sat)
(pop)
(push)
(assert (> candidate target))
(assert (<= (* candidate count) magnitude))(check-sat)
(pop)
; Products fit the signed 64-bit arithmetic domain, even for rejected candidates.
(push)
(assert (or (< (* candidate count) 0) (> (* candidate count) 4294901760)))(check-sat)
(pop)
; Admitted magnitude and its negation are representable.
(push)
(assert (or (< magnitude 0) (> magnitude 2147483648)))(check-sat)
(pop)
; An admitted boundary case accepts the top bit.
(push)
(assert (= count 65536))(assert (= target 32768))(assert (= candidate 32768))
(assert (<= (* candidate count) magnitude))(check-sat)
(pop)
; Rejected candidate immediately above the mathematical quotient.
(push)
(assert (= count 65536))(assert (= target 32767))(assert (= remainder 65535))
(assert (= candidate 32768))(assert (> (* candidate count) magnitude))(check-sat)
(pop)
