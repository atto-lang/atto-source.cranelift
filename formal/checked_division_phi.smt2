; Bounded diamond CFG: signed i64 division guard propagation.
; Abstract proof of guard definedness, not quotient computation or compiler refinement.
(set-logic QF_BV)
(set-option :timeout 10000)
(declare-const left Bool)
(declare-const nl (_ BitVec 64))
(declare-const dl (_ BitVec 64))
(declare-const nr (_ BitVec 64))
(declare-const dr (_ BitVec 64))
(declare-const replacement (_ BitVec 64))
(define-fun safe ((n (_ BitVec 64)) (d (_ BitVec 64))) Bool
  (and (distinct d #x0000000000000000)
       (not (and (= n #x8000000000000000) (= d #xffffffffffffffff)))))
(define-fun n () (_ BitVec 64) (ite left nl nr))
(define-fun d () (_ BitVec 64) (ite left dl dr))
(define-fun edge-proof () Bool (ite left (safe nl dl) (safe nr dr)))
; A proof must refer to both selected SSA operands on the same predecessor.
(push) (assert edge-proof) (assert (not (safe n d))) (check-sat) (pop)
; Inactive predecessor must not be required for a dynamically selected proof.
(push) (assert left) (assert (safe nl dl)) (assert (not (safe nr dr)))
(assert (not (safe n d))) (check-sat) (pop)
; If a divisor is replaced on the left edge, reprove that pair before joining.
(push) (assert (ite left (safe nl replacement) (safe nr dr)))
(assert (not (safe n (ite left replacement dr)))) (check-sat) (pop)
; Branch feasibility and a failing inactive edge are not vacuous.
(push) (assert left) (assert (safe nl dl)) (assert (not (safe nr dr)))
(check-sat) (pop)
(push) (assert (not left)) (assert (safe nr dr)) (assert (not (safe nl dl)))
(check-sat) (pop)
; Mutant: OR both edge facts without selecting the active edge.
(push) (assert (or (safe nl dl) (safe nr dr))) (assert (not (safe n d)))
(check-sat) (pop)
; Mutant: guard nonzero only, omitting signed MIN/-1 overflow.
(push) (assert (distinct d #x0000000000000000)) (assert (not (safe n d)))
(check-sat) (pop)
; Mutant: mismatched phi predecessor even when both original pairs are safe.
(push) (assert (safe nl dl)) (assert (safe nr dr))
(assert (not (safe n (ite left dr dl)))) (check-sat) (pop)
; Mutant: reuse stale divisor proof after changing SSA operand.
(push) (assert edge-proof) (assert (not (= replacement d)))
(assert (not (safe n replacement))) (check-sat) (pop)
