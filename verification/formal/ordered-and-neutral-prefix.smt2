; Ordered conjunction neutral-prefix abstraction; not production refinement.
(set-logic ALL)
(declare-datatypes () ((Outcome FalseValue TrueValue DivideFault OverflowFault)))
(define-fun ordered-and ((x Outcome) (y Outcome)) Outcome (ite (= x TrueValue) y x))
(declare-const x Outcome)
(declare-const y Outcome)
(declare-const suffix Outcome)
; Base: removing leading true preserves result/fault.
(push) (assert (not (= (ordered-and TrueValue x) x))) (check-sat) (pop)
; Inductive step: append any next operand to equal prefix results.
(push) (assert (not (= (ordered-and (ordered-and TrueValue x) y) (ordered-and x y)))) (check-sat) (pop)
; Arbitrary summarized suffix after any equal prefix.
(push) (assert (= x y)) (assert (not (= (ordered-and x suffix) (ordered-and y suffix)))) (check-sat) (pop)
; Trailing false cannot erase a preceding fault.
(push) (assert (or (= x DivideFault) (= x OverflowFault))) (assert (not (= (ordered-and x FalseValue) x))) (check-sat) (pop)
; Short circuit suppresses even a fault after false.
(push) (assert (not (= (ordered-and FalseValue x) FalseValue))) (check-sat) (pop)
; Mutation: replacing entire chain with false is wrong.
(push) (assert (= x DivideFault)) (assert (not (= (ordered-and (ordered-and TrueValue x) FalseValue) FalseValue))) (check-sat) (pop)
; Mutation: moving false before a fault is wrong.
(push) (assert (= x OverflowFault)) (assert (not (= (ordered-and x FalseValue) (ordered-and FalseValue x)))) (check-sat) (pop)
