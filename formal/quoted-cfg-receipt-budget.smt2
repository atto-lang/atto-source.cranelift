; Model a compact JSON quoted logical key and a nonnegative remaining receipt.
; Valid logical units exclude controls and backslashes; quotes cost one extra byte.
(set-logic QF_LIA)
(declare-const raw Int)
(declare-const quotes Int)
(declare-const rest Int)
(declare-const cap Int)
(assert (and (>= raw 1) (>= quotes 0) (<= quotes raw) (>= rest 1) (>= cap 2)))
; rest includes the terminating newline and all non-key metadata.
(define-fun key () Int (+ raw quotes 2))
(define-fun allowed () Bool (and (<= raw (- cap 2)) (<= quotes (- cap 2 raw))))
(push) (assert (distinct allowed (<= key cap))) (check-sat) (pop)
(push) (assert (not allowed)) (assert (<= (+ key rest) cap)) (check-sat) (pop)
(push) (assert allowed) (assert (< (- cap 2 raw quotes) 0)) (check-sat) (pop)
(push) (assert (= (+ key rest) cap)) (assert (not allowed)) (check-sat) (pop)
; The final receipt check cannot be removed.
(push) (assert allowed) (assert (> (+ key rest) cap)) (check-sat) (pop)
; Raw-only estimate can admit an impossible quote-heavy key.
(push) (assert (<= (+ raw 2) cap)) (assert (> key cap)) (check-sat) (pop)
