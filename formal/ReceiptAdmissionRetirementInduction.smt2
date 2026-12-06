; Arbitrary-index projection for a finite universe of receipt identities.
; Admission is dynamic, each identity is admitted at most once.
; Other-index local steps stutter; retire/publish project global atomic steps.
; Global publish requires every admitted receipt completed. No weak-memory or runtime refinement claim.
(set-logic ALL)
(declare-datatypes () ((State (mk (closed Bool) (published Bool) (phase Int) (owner Int) (credit Int)))))
; phases: 0 absent, 1 pending, 2 success, 3 failure, 4 success delivered, 5 failure delivered
; owners: 0 registry/absent, 1 callback, 2 snapshot
(define-fun bad ((s State)) Bool (or (= (phase s) 3) (= (phase s) 5)))
(define-fun err ((s State)) Int (ite (bad s) 1 0))
(define-fun initial () State (mk false false 0 0 0))
(define-fun inv ((s State)) Bool
 (and (<= 0 (phase s)) (<= (phase s) 5) (<= 0 (owner s)) (<= (owner s) 2)
  (=> (published s) (and (closed s) (distinct (phase s) 1)))
  (=> (= (phase s) 0) (= (owner s) 0))
  (=> (and (= (owner s) 0) (distinct (phase s) 0))
      (and (not (closed s)) (<= (phase s) 3)))
  (=> (= (owner s) 1) (>= (phase s) 4))
  (=> (= (owner s) 2) (and (closed s) (> (phase s) 0)))
  (= (credit s) (ite (or (= (owner s) 1) (and (= (owner s) 2) (published s))) (err s) 0))))
(define-fun admit-ready ((s State)) Bool (and (not (closed s)) (= (phase s) 0)))
(define-fun admit ((s State)) State (mk (closed s) (published s) 1 0 0))
(define-fun complete ((s State) (failure Bool)) State
 (mk (closed s) (published s) (ite failure 3 2) (owner s) (credit s)))
(define-fun cb-ready ((s State)) Bool (or (= (phase s) 2) (= (phase s) 3)))
(define-fun callback ((s State)) State
 (mk (closed s) (published s) (+ (phase s) 2) (ite (= (owner s) 0) 1 (owner s))
  (ite (= (owner s) 0) (err s) (credit s))))
(define-fun duplicate ((s State)) State s)
(define-fun retire ((s State)) State
 (mk true (published s) (phase s) (ite (and (> (phase s) 0) (= (owner s) 0)) 2 (owner s)) (credit s)))
(define-fun publish-ready ((s State)) Bool (and (closed s) (not (published s)) (distinct (phase s) 1)))
(define-fun publish ((s State)) State
 (mk (closed s) true (phase s) (owner s) (ite (= (owner s) 2) (err s) (credit s))))
(define-fun rank ((s State)) Int
 (+ (ite (published s) 2 (ite (closed s) 1 0))
 (ite (= (phase s) 0) 0 (ite (= (phase s) 1) 1 (ite (<= (phase s) 3) 2 3)))))
(declare-const s State)
(declare-const failure Bool)
; Each transition maintains invariant, and non-stuttering steps increase local rank.
; init
(push)(assert (not (inv initial)))(check-sat)(pop)
; admit
(push)(assert (and (inv s) (admit-ready s) (or (not (inv (admit s))) (<= (rank (admit s)) (rank s)))))(check-sat)(pop)
; complete
(push)(assert (and (inv s) (= (phase s) 1) (or (not (inv (complete s failure))) (<= (rank (complete s failure)) (rank s)))))(check-sat)(pop)
; callback
(push)(assert (and (inv s) (cb-ready s) (or (not (inv (callback s))) (<= (rank (callback s)) (rank s)))))(check-sat)(pop)
; duplicate
(push)(assert (and (inv s) (>= (phase s) 4) (or (not (inv (duplicate s))) (distinct (duplicate s) s))))(check-sat)(pop)
; retire
(push)(assert (and (inv s) (not (closed s)) (or (not (inv (retire s))) (<= (rank (retire s)) (rank s)))))(check-sat)(pop)
; publish
(push)(assert (and (inv s) (publish-ready s) (or (not (inv (publish s))) (<= (rank (publish s)) (rank s)))))(check-sat)(pop)
; published-credit
(push)(assert (and (inv s) (published s) (distinct (credit s) (err s))))(check-sat)(pop)
; credit-range
(push)(assert (and (inv s) (or (< (credit s) 0) (> (credit s) 1))))(check-sat)(pop)
; closed-no-admission
(push)(assert (and (inv s) (closed s) (admit-ready s)))(check-sat)(pop)
; published-complete
(push)(assert (and (inv s) (published s) (= (phase s) 1)))(check-sat)(pop)
; rank-bound
(push)(assert (and (inv s) (or (< (rank s) 0) (> (rank s) 5))))(check-sat)(pop)
; post-publication-callback
(push)(assert (and (inv s) (published s) (cb-ready s) (distinct (credit (callback s)) (credit s))))(check-sat)(pop)
; callback-owned
(push)(assert (and (= s (publish (retire (callback (complete (admit initial) true))))) (inv s) (= (credit s) 1)))(check-sat)(pop)
; snapshot-owned
(push)(assert (and (= s (callback (publish (complete (retire (admit initial)) true)))) (inv s) (= (credit s) 1)))(check-sat)(pop)
; empty-retirement
(push)(assert (and (= s (publish (retire initial))) (inv s) (= (phase s) 0) (= (credit s) 0)))(check-sat)(pop)
; late-admit
(push)(assert (and (= s (retire initial)) (inv s) (not (inv (admit s)))))(check-sat)(pop)
; lost-snapshot
(push)(assert (and (= s (admit initial)) (inv s) (not (inv (mk true false (phase s) 0 (credit s))))))(check-sat)(pop)
; drop-early
(push)(assert (and (= s (complete (admit initial) true)) (inv s) (not (inv (mk false false 5 1 0)))))(check-sat)(pop)
; double-snapshot
(push)(assert (and (= s (complete (retire (admit initial)) true)) (inv s) (not (inv (mk true false 5 2 1)))))(check-sat)(pop)
; duplicate-count
(push)(assert (and (= s (callback (complete (admit initial) true))) (inv s) (not (inv (mk false false 5 1 2)))))(check-sat)(pop)
; early-publish
(push)(assert (and (= s (retire (admit initial))) (inv s) (not (inv (publish s)))))(check-sat)(pop)
