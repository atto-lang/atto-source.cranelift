; Abstract all-or-nothing admission over a finite sequence of requirements.
; good means exact owner/type/binding/initialization, no forbidden ownership,
; no name collision and a unique schema slot, all evaluated on one snapshot.
; The counter is mathematical; no runtime capability follows from publication.
(set-logic QF_LIA)
(declare-const n Int)
(declare-const bad Int)
(declare-const live Bool)
(declare-const good Bool)
(declare-const complete Bool)
(declare-const schemaOK Bool)
(define-fun inv ((n Int) (bad Int) (live Bool)) Bool
  (and (<= 0 bad) (<= bad n) (= live (= bad 0))))
(define-fun nextBad () Int (+ bad (ite good 0 1)))
(define-fun nextLive () Bool (and live good))
(define-fun publish () Bool (and schemaOK live complete (> n 0)))
; Empty prefix and inductive preservation for arbitrary finite depth.
(push) (assert (not (inv 0 0 true))) (check-sat) (pop)
(push) (assert (inv n bad live)) (assert (not (inv (+ n 1) nextBad nextLive))) (check-sat) (pop)
; Successful publication cannot contain a bad requirement or incomplete scan.
(push) (assert (inv n bad live)) (assert publish) (assert (> bad 0)) (check-sat) (pop)
(push) (assert publish) (assert (not complete)) (check-sat) (pop)
(push) (assert publish) (assert (not schemaOK)) (check-sat) (pop)
(push) (assert publish) (assert (= n 0)) (check-sat) (pop)
(push) (assert (not live)) (assert nextLive) (check-sat) (pop)
; Nonvacuity, arbitrary large accepted batch.
(push) (assert (inv n bad live)) (assert (> n 1000000)) (assert publish) (check-sat) (pop)
; Mutants: last-result wins, omit current check, publish early, skip schema gate.
(push) (assert (inv n bad live)) (assert (> bad 0)) (assert good)
       (assert (not (inv (+ n 1) nextBad good))) (check-sat) (pop)
(push) (assert (inv n bad live)) (assert live) (assert (not good))
       (assert (not (inv (+ n 1) nextBad live))) (check-sat) (pop)
(push) (assert (inv n bad live)) (assert schemaOK) (assert live) (assert (> n 0)) (assert (not complete)) (check-sat) (pop)
(push) (assert (inv n bad live)) (assert live) (assert complete) (assert (> n 0)) (assert (not schemaOK)) (check-sat) (pop)
