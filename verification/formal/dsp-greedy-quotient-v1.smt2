; Canonical moving_average.atto blob 82383c52ee509a95df805c33d498d3dc2f4b6a7c.
; Abstract quotient decisions against mathematical floor, not compiler refinement.
(set-logic QF_LIA)
(declare-const target Int)
(declare-const q Int)
(declare-const bit Int)
(define-fun next () Int (ite (<= (+ q bit) target) (+ q bit) q))
(assert (and (<= 0 target) (<= target 32768)))
; Initial bit 32768, initial q=0.
(push)
(assert (not (< target 65536)))(check-sat)
(pop)
(assert (and (> bit 0) (<= 0 q) (<= q target) (< target (+ q (* 2 bit)))))
; Induction: the selected partial quotient cannot exceed target.
(push)
(assert (> next target))(check-sat)
(pop)
; Remaining error is smaller than current bit, hence next doubled half-bit.
(push)
(assert (>= (- target next) bit))(check-sat)
(pop)
; Last bit one establishes exact equality over integers.
(push)
(assert (= bit 1))(assert (distinct next target))(check-sat)
(pop)
; Both decisions are feasible, including maximum negative magnitude quotient.
(push)
(assert (= q 0))(assert (= bit 32768))(assert (= target 32768))(assert (= next 32768))(check-sat)
(pop)
(push)
(assert (= q 0))(assert (= bit 32768))(assert (= target 32767))(assert (= next 0))(check-sat)
(pop)
