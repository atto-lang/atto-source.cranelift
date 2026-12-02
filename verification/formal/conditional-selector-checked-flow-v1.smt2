; Abstract two-guard signed conditional-return contract.
; Each evaluated scalar operand returns status 0=success, 1=overflow,
; 2=division by zero, and a value meaningful only on success.
; Membership decisions are abstract pure predicates of the saved value.
; This is a contract model, NOT a proof of generated machine code.
(set-logic QF_BV)
(declare-const s1 (_ BitVec 2))
(declare-const s2 (_ BitVec 2))
(declare-const sf (_ BitVec 2))
(declare-const v1 (_ BitVec 64))
(declare-const v2 (_ BitVec 64))
(declare-const vf (_ BitVec 64))
(declare-const initial (_ BitVec 64))
(declare-const hit1 Bool)
(declare-const hit2 Bool)
(assert (and (bvule s1 #b10) (bvule s2 #b10) (bvule sf #b10)))
(define-fun next1 () Bool (and (= s1 #b00) (not hit1)))
(define-fun next2 () Bool (and next1 (= s2 #b00) (not hit2)))
(define-fun status () (_ BitVec 2)
  (ite (not next1) s1 (ite (not next2) s2 sf)))
(define-fun result () (_ BitVec 64)
  (ite (not (= status #b00)) initial (ite (not next1) v1 (ite (not next2) v2 vf))))
; A failing first operand preserves status and the caller output slot.
(push) (assert (not (= s1 #b00))) (assert (or next1 next2 (distinct status s1) (distinct result initial))) (check-sat) (pop)
; A first hit returns the exact full-width saved value; no later evaluation.
(push) (assert (= s1 #b00)) (assert hit1) (assert (or next1 next2 (distinct status #b00) (distinct result v1))) (check-sat) (pop)
; A first miss reaches the second operand.
(push) (assert (= s1 #b00)) (assert (not hit1)) (assert (not next1)) (check-sat) (pop)
; A failing second operand preserves status and the caller output slot.
(push) (assert next1) (assert (not (= s2 #b00))) (assert (or next2 (distinct status s2) (distinct result initial))) (check-sat) (pop)
; A second hit returns its exact saved value and skips fallback.
(push) (assert next1) (assert (= s2 #b00)) (assert hit2) (assert (or next2 (distinct status #b00) (distinct result v2))) (check-sat) (pop)
; Two misses reach fallback and propagate its status.
(push) (assert next1) (assert (= s2 #b00)) (assert (not hit2)) (assert (or (not next2) (distinct status sf))) (check-sat) (pop)
; A successful fallback returns its full-width value.
(push) (assert next2) (assert (= sf #b00)) (assert (distinct result vf)) (check-sat) (pop)
; Every failed outcome preserves the original caller slot.
(push) (assert (not (= status #b00))) (assert (distinct result initial)) (check-sat) (pop)
; SAT controls: later failures can coexist with an earlier success.
(push) (assert (= s1 #b00)) (assert hit1) (assert (= s2 #b10)) (assert (= sf #b01)) (assert (= result v1)) (assert (distinct v1 initial)) (check-sat) (pop)
; Mutation control: eagerly propagating the second failure would differ.
(push) (assert (= s1 #b00)) (assert hit1) (assert (= s2 #b10)) (assert (distinct status s2)) (check-sat) (pop)
; Mutation control: writing a failed operand value would differ.
(push) (assert (= s1 #b01)) (assert (distinct v1 initial)) (assert (distinct result v1)) (check-sat) (pop)
; Both misses and a failing fallback are reachable.
(push) (assert next2) (assert (= sf #b10)) (assert (= result initial)) (check-sat) (pop)
