; Pointwise lemma for arbitrary finite iovec prefix sums, mathematical integers.
; Each segment [p,p+l) has retained length R(p+l,w)-R(p,w).
; The global conservation theorem follows by telescoping adjacent boundaries.
; No claim about C++ refinement, machine-width sums, or physical completion.
(set-logic QF_LIA)
(define-fun R ((p Int) (w Int)) Int (ite (>= p w) (- p w) 0))
(define-fun seg ((p Int) (l Int) (w Int)) Int (- (R (+ p l) w) (R p w)))
(declare-const p Int)
(declare-const l Int)
(declare-const m Int)
(declare-const total Int)
(declare-const w Int)
(declare-const u Int)
(assert (and (>= p 0) (>= l 0) (>= m 0) (>= total (+ p l m)) (>= w 0) (<= w total) (>= u 0) (<= u (- total w))))
; Segment bounds.
(push)(assert (not (<= 0 (seg p l w) l)))(check-sat)(pop)
; Consumed-prefix semantics (not merely arbitrary conservation).
(push)(assert (<= (+ p l) w))(assert (distinct (seg p l w) 0))(check-sat)(pop)
(push)(assert (>= p w))(assert (distinct (seg p l w) l))(check-sat)(pop)
(push)(assert (< p w (+ p l)))(assert (distinct (seg p l w) (- (+ p l) w)))(check-sat)(pop)
; Adjacent split/merge preserves total retained length.
(push)(assert (distinct (+ (seg p l w) (seg (+ p l) m w)) (seg p (+ l m) w)))(check-sat)(pop)
; Prefix induction step: new prefix sum equals the residual boundary.
(push)(assert (distinct (+ (R p w) (seg p l w)) (R (+ p l) w)))(check-sat)(pop)
; Empty prefix and whole-vector endpoint yield exact conservation.
(push)(assert (distinct (R 0 w) 0))(check-sat)(pop)
(push)(assert (distinct (R total w) (- total w)))(check-sat)(pop)
; Repeated completion is composition on every boundary and every segment.
(push)(assert (distinct (R (R p w) u) (R p (+ w u))))(check-sat)(pop)
(push)(assert (distinct (seg (R p w) (seg p l w) u) (seg p l (+ w u))))(check-sat)(pop)
; A retained earlier segment means every later segment is untouched.
(push)(assert (> (seg p l w) 0))(assert (distinct (seg (+ p l) m w) m))(check-sat)(pop)
; Witnesses: zero-length, interior completion, crossing a segment boundary,
; two-stage completion, and a fully consumed vector.
(push)(assert (= l 0))(assert (> m 0))(check-sat)(pop)
(push)(assert (< p w (+ p l)))(check-sat)(pop)
(push)(assert (> l 0))(assert (> m 0))(assert (< (+ p l) w (+ p l m)))(check-sat)(pop)
(push)(assert (> w 0))(assert (> u 0))(assert (< (+ w u) total))(check-sat)(pop)
(push)(assert (= w total))(assert (> total 0))(check-sat)(pop)
