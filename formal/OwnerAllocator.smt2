; Linearized unsigned 64-bit owner allocator. Zero is permanent exhaustion.
; Proves abstract transition, not C++ memory model or cross-process uniqueness.
(set-logic QF_BV)
(define-fun next ((s (_ BitVec 64))) (_ BitVec 64) (ite (= s #x0000000000000000) s (bvadd s #x0000000000000001)))
(define-fun admitted ((s (_ BitVec 64))) Bool (not (= s #x0000000000000000)))
(define-fun issued ((s (_ BitVec 64))) (_ BitVec 64) (ite (admitted s) s #x0000000000000000))
(declare-const s (_ BitVec 64))
(declare-const prior (_ BitVec 64))
; Allocating at nonzero state never returns zero.
(push) (assert (admitted s)) (assert (= (issued s) #x0000000000000000)) (check-sat) (pop)
; Any nonterminal successor is strictly greater.
(push) (assert (not (= s #x0000000000000000))) (assert (not (= (next s) #x0000000000000000))) (assert (not (bvugt (next s) s))) (check-sat) (pop)
; Exhaustion absorbs all subsequent calls.
(push) (assert (= s #x0000000000000000)) (assert (not (= (next s) s))) (check-sat) (pop)
; MAX issued once, then exhausted.
(push) (assert (= s #xffffffffffffffff)) (assert (not (= (next s) #x0000000000000000))) (check-sat) (pop)
; Previously issued IDs remain strictly below a live next ID.
(push) (assert (bvult prior s)) (assert (not (= (next s) #x0000000000000000))) (assert (not (bvult prior (next s)))) (check-sat) (pop)
; Mutant: resetting to one at exhaustion reissues an earlier ID.
(push) (assert (= s #x0000000000000000)) (assert (= prior #x0000000000000001)) (assert (= prior (bvadd s #x0000000000000001))) (check-sat) (pop)
