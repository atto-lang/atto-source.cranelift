; Distinguished-slot receipt induction, arbitrary positive physical capacity,
; arbitrary other-slot debt. Abstract atomic operations and authenticated input.
; Facade and slot generation counters never wrap. No implementation refinement.
(set-logic QF_LIA)
(declare-const C Int)
(declare-const M Int)
(declare-const N Int)
(declare-const S Int)
(declare-const slot Int)
(declare-const epoch Int)
(declare-const gen Int)
(declare-const opened Bool)
(declare-const p Int)
(declare-const other Int)
(declare-const debt Int)
(declare-const re Int)
(declare-const rg Int)
(declare-const rs Int)
(declare-const op Int)
; phase: unused=0, queued=1, running=2, revoked queued=3, retired=4.
(define-fun charged ((p Int)) Int (ite (and (<= 1 p) (<= p 3)) 1 0))
(define-fun inv ((e Int) (g Int) (o Bool) (p Int) (a Int) (d Int)) Bool
  (and (> C 0) (> M 0) (> N 0) (> S 0) (<= 0 slot) (< slot S)
       (<= 1 e) (<= e M) (<= 0 g) (<= g N) (<= 0 p) (<= p 4)
       (= (= g 0) (= p 0)) (>= a 0) (= d (+ a (charged p))) (<= 0 d) (<= d C)
       (or o (= d 0))))
(define-fun auth () Bool (and opened (= re epoch) (= rg gen) (= rs slot) (> gen 0)))
(define-fun retire () Bool (and auth (or (= p 1) (= p 2) (= p 3))))
; issue=0, start=1, revoke=2, retire=3, denied receipt=4, close=5,
; replace=6, other admit=7, other retire=8, running timeout=9.
(define-fun pre () Bool
  (and (inv epoch gen opened p other debt)
       (or (and (= op 0) opened (or (= p 0) (= p 4)) (< gen N) (< debt C))
           (and (= op 1) auth (= p 1)) (and (= op 2) auth (= p 1))
           (and (= op 3) retire) (and (= op 4) (not retire))
           (and (= op 5) opened (= debt 0)) (and (= op 6) (not opened) (< epoch M))
           (and (= op 7) opened (< debt C)) (and (= op 8) opened (> other 0))
           (and (= op 9) auth (= p 2)))))
(define-fun en () Int (+ epoch (ite (= op 6) 1 0)))
(define-fun gn () Int (ite (= op 6) 0 (+ gen (ite (= op 0) 1 0))))
(define-fun on () Bool (ite (= op 5) false (ite (= op 6) true opened)))
(define-fun pn () Int (ite (= op 0) 1 (ite (= op 1) 2 (ite (= op 2) 3 (ite (= op 3) 4 (ite (= op 6) 0 p))))))
(define-fun an () Int (+ other (ite (= op 7) 1 (ite (= op 8) (- 1) 0))))
(define-fun dn () Int (+ debt (ite (or (= op 0) (= op 7)) 1 (ite (or (= op 3) (= op 8)) (- 1) 0))))
; Safety: initialization, inductive preservation, authenticated one-credit
; retirement, denial stutter, duplicate denial, stale identity denial,
; new generation fencing, replacement isolation, exhaustion, timeout debt.
(push) (assert (> C 0)) (assert (> M 0)) (assert (> N 0)) (assert (> S 0)) (assert (<= 0 slot)) (assert (< slot S)) (assert (not (inv 1 0 true 0 0 0))) (check-sat) (pop)
(push) (assert pre) (assert (not (inv en gn on pn an dn))) (check-sat) (pop)
(push) (assert pre) (assert (= op 3)) (assert (or (not auth) (distinct dn (- debt 1)) (distinct pn 4) (distinct an other))) (check-sat) (pop)
(push) (assert pre) (assert (= op 4)) (assert (or (distinct en epoch) (distinct gn gen) (distinct on opened) (distinct pn p) (distinct an other) (distinct dn debt))) (check-sat) (pop)
(push) (assert pre) (assert (= p 4)) (assert (= op 3)) (check-sat) (pop)
(push) (assert pre) (assert (= op 3)) (assert (or (distinct re epoch) (distinct rg gen) (distinct rs slot))) (check-sat) (pop)
(push) (assert pre) (assert (= op 0)) (assert (or (<= gn gen) (distinct en epoch))) (check-sat) (pop)
(push) (assert pre) (assert (= op 6)) (assert (or (<= en epoch) (distinct gn 0) (distinct dn 0) (distinct pn 0))) (check-sat) (pop)
(push) (assert pre) (assert (or (and (= gen N) (= op 0)) (and (= epoch M) (= op 6)))) (check-sat) (pop)
(push) (assert pre) (assert (or (= op 2) (= op 9))) (assert (or (distinct dn debt) (distinct gn gen) (distinct en epoch))) (check-sat) (pop)
; Positive covers: reuse, replacement, duplicate denial, live retirement with other debt.
(push) (assert pre) (assert (= op 0)) (assert (= p 4)) (check-sat) (pop)
(push) (assert pre) (assert (= op 6)) (assert (= p 4)) (check-sat) (pop)
(push) (assert pre) (assert (= op 4)) (assert auth) (assert (= p 4)) (check-sat) (pop)
(push) (assert pre) (assert (= op 3)) (assert (> other 0)) (check-sat) (pop)
; Weakened guards: old facade, old slot generation, wrong slot, duplicate
; retirement with other debt, generation exhaustion, premature timeout refund.
(push) (assert (inv epoch gen opened p other debt)) (assert opened) (assert (= op 3)) (assert (= p 2)) (assert (<= 1 re)) (assert (< re epoch)) (assert (= rg gen)) (assert (= rs slot)) (assert (distinct dn debt)) (check-sat) (pop)
(push) (assert (inv epoch gen opened p other debt)) (assert opened) (assert (= op 3)) (assert (= p 2)) (assert (= re epoch)) (assert (<= 1 rg)) (assert (< rg gen)) (assert (= rs slot)) (assert (distinct dn debt)) (check-sat) (pop)
(push) (assert (inv epoch gen opened p other debt)) (assert opened) (assert (= op 3)) (assert (= p 2)) (assert (= re epoch)) (assert (= rg gen)) (assert (<= 0 rs)) (assert (< rs S)) (assert (distinct rs slot)) (assert (distinct dn debt)) (check-sat) (pop)
(push) (assert (inv epoch gen opened p other debt)) (assert opened) (assert (= op 3)) (assert (= p 4)) (assert auth) (assert (> other 0)) (assert (not (inv en gn on pn an dn))) (check-sat) (pop)
(push) (assert (inv epoch gen opened p other debt)) (assert opened) (assert (= op 0)) (assert (= p 4)) (assert (= gen N)) (assert (< debt C)) (assert (not (inv en gn on pn an dn))) (check-sat) (pop)
(push) (assert pre) (assert (= op 2)) (assert (not (inv en gn on pn an (- dn 1)))) (check-sat) (pop)
