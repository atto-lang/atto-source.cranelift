; Two sequential signed endpoint traps preserve the union guard.
; Abstract model for all ordered signed i32 threshold pairs, not a CLIF verifier.
(set-logic QF_BV)
(declare-const x (_ BitVec 32))
(declare-const lo (_ BitVec 32))
(declare-const hi (_ BitVec 32))
(assert (bvsle lo hi))
(define-fun low () Bool (bvslt x lo))
(define-fun high () Bool (bvsgt x hi))
(define-fun sequential-trap () Bool (or low (and (not low) high)))
(define-fun admitted () Bool (and (not low) (not high)))
(push)(assert (distinct sequential-trap (or low high)))(check-sat)(pop)
(push)(assert (and low high))(check-sat)(pop)
(push)(assert (distinct admitted (and (bvsle lo x) (bvsle x hi))))(check-sat)(pop)
; Each individual trap is necessary.
(push)(assert low)(assert (not high))(check-sat)(pop)
(push)(assert high)(assert (not low))(check-sat)(pop)
; Treating either endpoint as exclusive incorrectly rejects a legal boundary.
(push)(assert (= x lo))(assert admitted)(assert (bvsle x lo))(check-sat)(pop)
(push)(assert (= x hi))(assert admitted)(assert (bvsge x hi))(check-sat)(pop)
