; Relates ArbitraryPrefixAccounting and ArbitraryPrefixRetirement.
; Mathematical integers, finite ordered segments, not OS/runtime refinement.
(set-logic QF_LIA)
(define-fun mn ((a Int) (b Int)) Int (ite (<= a b) a b))
(define-fun mx ((a Int) (b Int)) Int (ite (>= a b) a b))
(define-fun R ((p Int) (w Int)) Int (mx 0 (- p w)))
(define-fun boundary ((p Int) (l Int) (w Int)) Int (- (R (+ p l) w) (R p w)))
(define-fun clipped ((p Int) (l Int) (w Int)) Int (- l (mn l (mx 0 (- w p)))))
(declare-const p Int)
(declare-const l Int)
(declare-const w Int)
(declare-const u Int)
(declare-const t Int)
(declare-const cap Int)
(declare-const delta Int)
(assert (and (<= 0 p) (<= 0 l) (<= (+ p l) t) (<= 0 w t) (<= 0 u (- t w)) (<= 0 t cap)))
; Equivalence of independently specified per-segment functions.
(push)(assert (distinct (boundary p l w) (clipped p l w)))(check-sat)(pop)
; The two-segment specialization agrees with its left and right functions.
(push)(assert (distinct (boundary 0 p w) (- p (mn p w))))(check-sat)(pop)
(push)(assert (= t (+ p l)))(assert (distinct (+ (- p (mn p w)) (boundary p l w)) (- t w)))(check-sat)(pop)
; Exact bounded prefix accumulation cannot exceed the chosen cap.
(push)(assert (not (<= 0 (R p w) (+ (R p w) (boundary p l w)) cap)))(check-sat)(pop)
; Repeated retirement using either representation agrees.
(push)(assert (distinct (clipped (R p w) (boundary p l w) u) (boundary p l (+ w u))))(check-sat)(pop)
; A pre-addition cap check is equivalent to mathematical bounded addition.
(push)(assert (distinct (<= delta (- cap p)) (<= (+ p delta) cap)))(check-sat)(pop)
; Mutation controls: dropping the segment offset changes a later segment.
(push)(assert (> p 0))(assert (distinct (clipped 0 l w) (boundary p l w)))(check-sat)(pop)
; A missing clamp produces a negative remaining length.
(push)(assert (< (+ p l) w))(assert (< (- l (mx 0 (- w p))) 0))(check-sat)(pop)
; A rejected oversized addition is reachable.
(push)(assert (> delta (- cap p)))(assert (>= delta 0))(check-sat)(pop)
; Cap boundary is reachable, rather than an impossible premise.
(push)(assert (= (+ p l) cap))(assert (> p 0))(assert (> l 0))(check-sat)(pop)
