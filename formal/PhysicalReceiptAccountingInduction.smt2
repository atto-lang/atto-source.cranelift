; Arbitrary-index inductive safety argument for a fixed finite admitted receipt set.
; Pick any receipt i. Completion/callback at j != i stutters on i.
; Retirement snapshots every active receipt; publication requires every snapshot
; receipt finished. The local projection therefore requires finished(i) for
; snapshot ownership. Induction is independent of the size of the admitted set.
; Abstract exact per-receipt accounting, not JVM ordering, admission/replay,
; finite ledger saturation, progress, or production refinement.
(set-logic ALL)
(declare-datatypes () ((State (mk (retired Bool) (published Bool) (owner Int) (finished Bool) (bad Bool) (delivered Bool) (credit Int)))))
; owner: 0 active; 1 callback; 2 snapshot.
(define-fun err ((s State)) Int (ite (bad s) 1 0))
(define-fun initial () State (mk false false 0 false false false 0))
(define-fun inv ((s State)) Bool
 (and (<= 0 (owner s)) (<= (owner s) 2)
      (=> (retired s) (not (= (owner s) 0)))
      (=> (= (owner s) 2) (retired s))
      (=> (published s) (retired s))
      (=> (not (finished s)) (not (bad s)))
      (=> (delivered s) (finished s))
      (=> (= (owner s) 0) (and (not (delivered s)) (= (credit s) 0)))
      (=> (= (owner s) 1) (and (delivered s) (= (credit s) (err s))))
      (=> (= (owner s) 2)
          (and (= (credit s) (ite (published s) (err s) 0))
               (=> (published s) (finished s))))))
(define-fun complete ((s State) (failure Bool)) State
 (mk (retired s) (published s) (owner s) true failure (delivered s) (credit s)))
(define-fun callback ((s State)) State
 (mk (retired s) (published s) (ite (= (owner s) 0) 1 (owner s))
     (finished s) (bad s) true (ite (= (owner s) 0) (err s) (credit s))))
(define-fun retire ((s State)) State
 (mk true (published s) (ite (= (owner s) 0) 2 (owner s))
     (finished s) (bad s) (delivered s) (credit s)))
(define-fun publish ((s State)) State
 (mk (retired s) true (owner s) (finished s) (bad s) (delivered s)
     (ite (= (owner s) 2) (err s) (credit s))))
(define-fun can-publish ((s State)) Bool
 (and (retired s) (not (published s)) (=> (= (owner s) 2) (finished s))))
(define-fun cb-ready ((s State)) Bool (and (finished s) (not (delivered s))))
(define-fun drop-early ((s State)) State
 (mk (retired s) (published s) 1 (finished s) (bad s) true 0))
(define-fun double-count ((s State)) State
 (mk (retired s) (published s) (owner s) (finished s) (bad s) true (+ (credit s) (err s))))
(declare-const s State)
(declare-const failure Bool)
; Initialization and four transition inductiveness queries.
(push)(assert (not (inv initial)))(check-sat)(pop)
(push)(assert (inv s))(assert (not (finished s)))(assert (not (inv (complete s failure))))(check-sat)(pop)
(push)(assert (inv s))(assert (cb-ready s))(assert (not (inv (callback s))))(check-sat)(pop)
(push)(assert (inv s))(assert (not (retired s)))(assert (not (inv (retire s))))(check-sat)(pop)
(push)(assert (inv s))(assert (can-publish s))(assert (not (inv (publish s))))(check-sat)(pop)
; Publication entails completion and exactly one credit iff failed.
(push)(assert (inv s))(assert (published s))(assert (or (not (finished s)) (distinct (credit s) (err s))))(check-sat)(pop)
(push)(assert (inv s))(assert (or (< (credit s) 0) (> (credit s) 1)))(check-sat)(pop)
(push)(assert (inv s))(assert (published s))(assert (cb-ready s))(assert (distinct (credit (callback s)) (credit s)))(check-sat)(pop)
; Positive concrete witnesses: callback-owned failure, snapshot-owned failure.
(push)(assert (= s (publish (retire (callback (complete initial true))))))(assert (inv s))(assert (= (credit s) 1))(check-sat)(pop)
(push)(assert (= s (callback (publish (complete (retire initial) true)))))(assert (inv s))(assert (= (credit s) 1))(check-sat)(pop)
; Fault controls, each reachable from initialization using legal baseline steps.
(push)(assert (= s (complete initial true)))(assert (inv s))(assert (not (inv (drop-early s))))(check-sat)(pop)
(push)(assert (= s (publish (complete (retire initial) true))))(assert (inv s))(assert (cb-ready s))(assert (not (inv (double-count s))))(check-sat)(pop)
(push)(assert (= s (retire initial)))(assert (inv s))(assert (not (can-publish s)))(assert (not (inv (publish s))))(check-sat)(pop)
