; Joint STOP caller-return and physical quiescence trace spectrum.
; Atomic aggregate projection, finite accepted work, no new publication/precheck,
; single selected STOP caller, enabled settlement/completion; not wall-clock or runtime refinement.
(set-logic QF_LIA)
(declare-const A Int)
(declare-const Q Int)
(declare-const C Int)
(declare-const q Int)
(declare-const r Int)
(declare-const d Int)
(declare-const o Int)
(declare-const w Int)
(declare-const p Int)
(declare-const u Int)
(declare-const b Int)
(declare-const s Int)
(declare-const k Int)
(assert (and (>= A 0) (> Q 0) (> C 0)))
(define-fun valid ((q Int) (r Int) (d Int) (o Int) (w Int) (p Int) (u Int)) Bool
  (and (<= 0 q) (<= q Q) (>= r 0) (>= d 0) (>= o 0)
       (<= (+ q r d o) A) (<= 0 w) (<= w C) (>= p 0)
       (<= (+ r p) w) (<= 0 u) (<= u 1)
       (=> (= u 0) (and (= q 0) (= d 0)))))
(define-fun rank ((q Int) (r Int) (d Int) (o Int) (w Int) (p Int) (u Int)) Int (+ (* 2 q) r d o w p u))
(define-fun spec ((q Int) (r Int) (d Int) (o Int) (w Int) (p Int) (u Int) (b Int) (s Int) (k Int)) Bool
  (and (>= b 0) (>= s 0) (>= k 0) (<= k q) (<= k p)
       (= (+ b s k) (rank q r d o w p u))
       (ite (= u 1) (>= b (+ q d 1)) (= b 0))))
(assert (valid q r d o w p u))
(define-fun R () Int (rank q r d o w p u))
(define-fun claimed () Bool (spec q r d o w p u b s k))
(define-fun terminal () Bool (and (= R 0) (= b 0) (= s 0) (= k 0)))
(define-fun claim () Bool (and (and (> q 0) (> p 0)) (spec (- q 1) (+ r 1) d o w (- p 1) u (- b u) (- s (- 1 u)) (- k 1))))
(define-fun removeOwn () Bool (and (and (> q 0) (= u 1)) (spec (- q 1) r (+ d 1) o w p u (- b u) (- s (- 1 u)) k)))
(define-fun removeOther () Bool (and (> q 0) (spec (- q 1) r d (+ o 1) w p u (- b u) (- s (- 1 u)) k)))
(define-fun settleOwn () Bool (and (> d 0) (spec q r (- d 1) o w p u (- b u) (- s (- 1 u)) k)))
(define-fun settleOther () Bool (and (> o 0) (spec q r d (- o 1) w p u (- b u) (- s (- 1 u)) k)))
(define-fun finish () Bool (and (> r 0) (spec q (- r 1) d o w p u (- b u) (- s (- 1 u)) k)))
(define-fun abandon () Bool (and (> p 0) (spec q r d o w (- p 1) u (- b u) (- s (- 1 u)) k)))
(define-fun exit () Bool (and (> w (+ r p)) (spec q r d o (- w 1) p u (- b u) (- s (- 1 u)) k)))
(define-fun returnOwn () Bool (and (and (= u 1) (= q 0) (= d 0)) (spec q r d o w p 0 (- b u) (- s (- 1 u)) k)))
(define-fun recurrence () Bool (or terminal claim removeOwn removeOther settleOwn settleOther finish abandon exit returnOwn))
; Every admitted triple has a first step or is terminal.
(push) (assert (and claimed (not recurrence))) (check-sat) (pop)
; Every terminal/first-step witness belongs to the spectrum.
(push) (assert (and recurrence (not claimed))) (check-sat) (pop)
; Nonnegative rank.
(push) (assert (< R 0)) (check-sat) (pop)
; Every transition preserves the invariant and strictly decreases rank.
(push) (assert (or (and (and (> q 0) (> p 0)) (or (not (valid (- q 1) (+ r 1) d o w (- p 1) u)) (>= (rank (- q 1) (+ r 1) d o w (- p 1) u) R)))
    (and (and (> q 0) (= u 1)) (or (not (valid (- q 1) r (+ d 1) o w p u)) (>= (rank (- q 1) r (+ d 1) o w p u) R)))
    (and (> q 0) (or (not (valid (- q 1) r d (+ o 1) w p u)) (>= (rank (- q 1) r d (+ o 1) w p u) R)))
    (and (> d 0) (or (not (valid q r (- d 1) o w p u)) (>= (rank q r (- d 1) o w p u) R)))
    (and (> o 0) (or (not (valid q r d (- o 1) w p u)) (>= (rank q r d (- o 1) w p u) R)))
    (and (> r 0) (or (not (valid q (- r 1) d o w p u)) (>= (rank q (- r 1) d o w p u) R)))
    (and (> p 0) (or (not (valid q r d o w (- p 1) u)) (>= (rank q r d o w (- p 1) u) R)))
    (and (> w (+ r p)) (or (not (valid q r d o (- w 1) p u)) (>= (rank q r d o (- w 1) p u) R)))
    (and (and (= u 1) (= q 0) (= d 0)) (or (not (valid q r d o w p 0)) (>= (rank q r d o w p 0) R))))) (check-sat) (pop)
; Zero rank means exactly terminal returned, physically retired state.
(push) (assert (not (= (= R 0) (and (= q 0) (= r 0) (= d 0) (= o 0) (= w 0) (= p 0) (= u 0))))) (check-sat) (pop)
; Constructive nonempty spectrum for every valid state (no claims, earliest return).
(push) (assert (not (spec q r d o w p u (ite (= u 1) (+ q d 1) 0) (- R (ite (= u 1) (+ q d 1) 0)) 0))) (check-sat) (pop)
; After return, no claims and no further before-return transitions.
(push) (assert (and claimed (= u 0) (or (> k 0) (> b 0)))) (check-sat) (pop)
; Mutation: omit claim transition.
(push) (assert (and claimed (not (or terminal removeOwn removeOther settleOwn settleOther finish abandon exit returnOwn)))) (check-sat) (pop)
; Mutation: omit sibling receipt settlement.
(push) (assert (and claimed (not (or terminal claim removeOwn removeOther settleOwn finish abandon exit returnOwn)))) (check-sat) (pop)
; Mutation: omit own receipt guard at return.
(push) (assert (and (not claimed) (or terminal claim removeOwn removeOther settleOwn settleOther finish abandon exit (and (= u 1) (= q 0) (spec q r d o w p 0 (- b u) (- s (- 1 u)) k))))) (check-sat) (pop)
; Nonvacuity: early return with live carrier.
(push) (assert (and claimed (= u 1) (= q 0) (= d 0) (= w 1) (= b 1) (> s 0))) (check-sat) (pop)
; Nonvacuity: claim and delayed return.
(push) (assert (and claimed (= u 1) (> k 0) (= s 0))) (check-sat) (pop)
