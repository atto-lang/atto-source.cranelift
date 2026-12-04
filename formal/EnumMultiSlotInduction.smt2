; Abstract atomic loan table: arbitrary nonnegative slot and root identities.
; Each slot has a monotone generation capped at symbolic positive MAX.
; No root/issuer reuse; no concurrent implementation or memory-ordering proof.
; The move/suspend admission premises are per-observed-slot consequences of
; a global check; this model does not implement or prove that global check.
(set-logic QF_AUFLIA)
(set-option :timeout 10000)
(declare-const MAX Int)
(assert (> MAX 0))
(declare-const owner (Array Int Int)) ; -1 idle
(declare-const generation (Array Int Int))
(declare-const live (Array Int Bool))
(declare-const i Int) ; arbitrary observed slot
(declare-const slot Int) ; selected slot
(declare-const root Int)
(declare-const ticketSlot Int)
(declare-const ticketGeneration Int)
(declare-const op Int) ; 0 grant, 1 release, 2 read, 3 move, 4 suspend
(assert (and (>= i 0) (>= slot 0) (>= root 0)))
(define-fun inv ((o (Array Int Int)) (g (Array Int Int)) (l (Array Int Bool)) (j Int)) Bool
  (and (>= (select o j) (- 1)) (<= 0 (select g j) MAX)
       (=> (>= (select o j) 0)
           (and (> (select g j) 0) (select l (select o j))))))
(define-fun authorized () Bool
  (and (= ticketSlot slot) (= (select owner slot) root)
       (= ticketGeneration (select generation slot)) (select live root)))
(define-fun allowed () Bool
  (or (and (= op 0) (= (select owner slot) (- 1))
           (< (select generation slot) MAX) (select live root))
      (and (or (= op 1) (= op 2)) authorized)
      (and (= op 3) (select live root) (not (= (select owner i) root))
           (not (= (select owner slot) root)))
      (and (= op 4) (= (select owner i) (- 1)) (= (select owner slot) (- 1)))))
(define-fun next-owner () (Array Int Int)
  (ite (= op 0) (store owner slot root)
       (ite (= op 1) (store owner slot (- 1)) owner)))
(define-fun next-generation () (Array Int Int)
  (ite (= op 0) (store generation slot (+ 1 (select generation slot))) generation))
(define-fun next-live () (Array Int Bool)
  (ite (= op 3) (store live root false) live))
; Initial table invariant at arbitrary index.
(push)
(assert (= (select owner i) (- 1)))
(assert (= (select generation i) 0))
(assert (not (inv owner generation live i)))
(check-sat) ; unsat
(pop)
(assert (inv owner generation live i))
(assert (inv owner generation live slot))
; Arbitrary-index preservation for admitted atomic operations.
(push)
(assert allowed)
(assert (not (inv next-owner next-generation next-live i)))
(check-sat) ; unsat
(pop)
; Nonselected slots are unchanged by grant/release, including same-root loans.
(push)
(assert allowed) (assert (or (= op 0) (= op 1))) (assert (not (= i slot)))
(assert (or (not (= (select next-owner i) (select owner i)))
            (not (= (select next-generation i) (select generation i)))))
(check-sat) ; unsat
(pop)
; Every issuance strictly advances the selected frontier, no wrapping.
(push)
(assert allowed) (assert (= op 0))
(assert (or (<= (select next-generation slot) (select generation slot))
            (> (select next-generation slot) MAX)))
(check-sat) ; unsat
(pop)
; All transitions preserve monotonicity of the arbitrary slot frontier.
(push)
(assert allowed)
(assert (< (select next-generation i) (select generation i)))
(check-sat) ; unsat
(pop)
; A previously issued ticket cannot authenticate against the newly granted slot.
(push)
(assert allowed) (assert (= op 0))
(assert (<= ticketGeneration (select generation slot)))
(assert (= ticketGeneration (select next-generation slot)))
(check-sat) ; unsat
(pop)
; Read/release must authenticate slot, root and generation.
(push)
(assert allowed) (assert (or (= op 1) (= op 2)))
(assert (or (not (= ticketSlot slot)) (not (= root (select owner slot)))
            (not (= ticketGeneration (select generation slot))) (not (select live root))))
(check-sat) ; unsat
(pop)
; No move or suspension with a conflicting active observed loan.
(push)
(assert allowed)
(assert (or (and (= op 3) (= (select owner i) root))
            (and (= op 4) (>= (select owner i) 0))))
(check-sat) ; unsat
(pop)
; Exhausted idle slot cannot issue another ticket.
(push)
(assert allowed) (assert (= op 0)) (assert (= (select generation slot) MAX))
(check-sat) ; unsat
(pop)
; Witness final generation remains readable, including a sibling on same root.
(push)
(assert allowed) (assert (= op 2)) (assert (not (= slot i)))
(assert (= (select owner i) root))
(assert (= (select generation i) MAX)) (assert (= ticketGeneration MAX))
(check-sat) ; sat
(pop)
; Witness grant from one below cap.
(push)
(assert allowed) (assert (= op 0)) (assert (= (select generation slot) (- MAX 1)))
(check-sat) ; sat
(pop)
; Mutation: omitting slot identity permits foreign-slot ticket.
(push)
(assert (= (select owner slot) root)) (assert (select live root))
(assert (= ticketGeneration (select generation slot))) (assert (not (= ticketSlot slot)))
(check-sat) ; sat
(pop)
; Mutation: reset after release destroys monotonic frontier.
(push)
(assert allowed) (assert (= op 1))
(assert (< (select (store generation slot 0) slot) (select generation slot)))
(check-sat) ; sat
(pop)
; Mutation: releasing sibling would erase another live loan.
(push)
(assert allowed) (assert (= op 1)) (assert (not (= i slot)))
(assert (>= (select owner i) 0))
(assert (not (= (select (store next-owner i (- 1)) i) (select owner i))))
(check-sat) ; sat
(pop)
; Mutation: allow grant at MAX, then wrap to one and reissue a stale ticket.
(push)
(assert (= (select owner slot) (- 1))) (assert (= (select generation slot) MAX))
(assert (select live root)) (assert (= ticketGeneration 1))
(assert (<= ticketGeneration (select generation slot)))
(check-sat) ; sat
(pop)
