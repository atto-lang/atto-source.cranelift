; Abstract coherence obligations for a generation-checked result reader.
; States are ordered by generation, then phase; only the completed phase is read.
; Assumes release/acquire handoff and atomic coherence; not a C++ memory-model solver.
(set-logic QF_LIA)
(declare-const token Int)
(declare-const first Int)
(declare-const last Int)
(declare-const payload Int)
(declare-const reset Bool)
(declare-const handoff Bool)
(assert (and (> token 0) (> first 0) (> last 0) (> payload 0)))
; First state check observes completion of token. A read cannot go backwards.
(assert (= first token))
(assert (>= last first))
; First acquire observes completed publication; older payloads are forbidden.
(assert (>= payload first))
; A reset is written only for a subsequent generation.
(assert (=> reset (> payload first)))
; If a payload write is read with release/acquire, its preceding recycle CAS
; happens-before the final state check; coherence prevents an older generation.
(assert (=> handoff (>= last payload)))
(define-fun accepted () Bool (= last token))
; 1: accepted read with synchronization cannot return later generation.
(push)
(assert handoff) (assert accepted) (assert (> payload token))
(check-sat)
(pop)
; 2: accepted read cannot return older generation.
(push)
(assert accepted) (assert (< payload token))
(check-sat)
(pop)
; 3: a reset cannot pass the final check under handoff.
(push)
(assert handoff) (assert reset) (assert accepted)
(check-sat)
(pop)
; 4: stable completed result is admissible (positive control).
(push)
(assert handoff) (assert accepted) (assert (= payload token)) (assert (not reset))
(check-sat)
(pop)
; 5: removing payload handoff leaves a later-generation read admissible.
(push)
(assert (not handoff)) (assert accepted) (assert (> payload token))
(check-sat)
(pop)
; 6: dropping final state check permits a reset to be returned.
(push)
(assert handoff) (assert reset) (assert (> last token))
(check-sat)
(pop)
