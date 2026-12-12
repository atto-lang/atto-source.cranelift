; Crash-safe issuer reservation, abstract serialized durable store.
; D is durable high-water mark, P ghost maximum ever published,
; R a volatile unpublished reservation, zero means none.
; Crash discards R but cannot roll back D. Publish once, after durability.
; Assumes a single exclusive allocator, atomic durable commit, no rollback,
; and truthful restart reads. Not a filesystem or concurrent runtime proof.
(set-logic QF_LIA)
(set-option :timeout 10000)
(declare-const cap Int)
(declare-const d Int)
(declare-const p Int)
(declare-const r Int)
(declare-const op Int) ; 0 durable reserve, 1 publish, 2 crash, other stutter
(declare-const historical Int)
(assert (> cap 0))
(define-fun inv ((dd Int) (pp Int) (rr Int)) Bool
  (and (<= 0 pp dd cap)
       (or (= rr 0) (and (= rr dd) (> rr pp)))))
(define-fun reserve () Bool (and (= op 0) (= r 0) (< d cap)))
(define-fun publish () Bool (and (= op 1) (> r 0)))
(define-fun crash () Bool (= op 2))
(define-fun nd () Int (ite reserve (+ d 1) d))
(define-fun np () Int (ite publish r p))
(define-fun nr () Int (ite reserve (+ d 1) (ite (or publish crash) 0 r)))
; Initial state.
(push)
(assert (not (inv 0 0 0)))
(check-sat)
(pop)
(assert (inv d p r))
; Inductive preservation of durable/published/reserved ordering.
(push)
(assert (not (inv nd np nr)))
(check-sat)
(pop)
; Durable frontier cannot decrease or overflow.
(push)
(assert (not (<= d nd cap)))
(check-sat)
(pop)
; Published frontier is monotonic.
(push)
(assert (< np p))
(check-sat)
(pop)
; Publication cannot reuse any historical identity.
(push)
(assert publish) (assert (<= 1 historical p))
(assert (= r historical))
(check-sat)
(pop)
; Publication requires an already durable reservation and consumes it.
(push)
(assert publish) (assert (not (and (= r d) (= nd d) (= np r) (= nr 0))))
(check-sat)
(pop)
; Crash loses only unpublished volatile state, not durable history.
(push)
(assert crash) (assert (not (and (= nd d) (= np p) (= nr 0))))
(check-sat)
(pop)
; No reserve at cap, but a final durable reservation can still publish.
(push)
(assert (= d cap)) (assert reserve)
(check-sat)
(pop)
; No simultaneous reservation and publication.
(push)
(assert reserve) (assert publish)
(check-sat)
(pop)
; Duplicate publication without a fresh reserve is impossible.
(push)
(assert publish) (assert (> nr 0))
(check-sat)
(pop)
; Rejected action does not mutate any state.
(push)
(assert (not reserve)) (assert (not publish)) (assert (not crash))
(assert (or (not (= nd d)) (not (= np p)) (not (= nr r))))
(check-sat)
(pop)
; Witness final identity can be published.
(push)
(assert (= d cap)) (assert publish) (assert (= np cap))
(check-sat)
(pop)
; Witness a crash can burn an unpublished identity.
(push)
(assert crash) (assert (> r 0)) (assert (> nd np)) (assert (= nr 0))
(check-sat)
(pop)
; Mutant: publish before durable write; crash leaves D unchanged,
; next durable reserve selects the same already exposed identity.
(push)
(assert (= r 0)) (assert (< d cap))
(define-fun exposed () Int (+ d 1))
(define-fun restart-d () Int d)
(define-fun reissued () Int (+ restart-d 1))
(assert (= exposed reissued))
(assert (not (inv restart-d exposed 0)))
(check-sat)
(pop)
; Mutant: rollback durable frontier to zero after a published identity.
(push)
(assert (>= p 1)) (assert (= historical 1))
(assert (<= historical p))
(assert (= historical (+ 0 1)))
(assert (not (inv 0 p 0)))
(check-sat)
(pop)
; Mutant: do not clear reservation on publish; it remains eligible
; for a second publication under the same (> r 0) predicate.
(push)
(assert publish)
(assert (> r 0))
(assert (not (inv nd np r)))
(check-sat)
(pop)
; Mutant: roll back a burned reservation after crash.
; A subsequent reserve reissues the previously reserved identifier.
(push)
(assert crash) (assert (> r 0))
(define-fun rolled-d () Int (- d 1))
(assert (<= p rolled-d))
(assert (= (+ rolled-d 1) r))
(assert (< rolled-d d))
(check-sat)
(pop)
