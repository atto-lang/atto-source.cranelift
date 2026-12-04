; Abstract two-root, two-slot immutable loan protocol; unbounded mathematical epochs.
; No claim about finite integer wraparound, compiler refinement, or concurrency.
(set-logic ALL)
(declare-datatypes ((State 0)) (((st (l0 Bool) (l1 Bool) (r0 Int) (r1 Int) (e0 Int) (e1 Int)))))
(define-fun live ((s State) (r Int)) Bool
  (or (and (= r 0) (l0 s)) (and (= r 1) (l1 s))))
(define-fun root ((s State) (i Int)) Int (ite (= i 0) (r0 s) (r1 s)))
(define-fun epoch ((s State) (i Int)) Int (ite (= i 0) (e0 s) (e1 s)))
(define-fun slot ((i Int)) Bool (or (= i 0) (= i 1)))
(define-fun inv ((s State)) Bool
  (and (>= (e0 s) 0) (>= (e1 s) 0)
       (or (= (r0 s) (- 1)) (and (live s (r0 s)) (> (e0 s) 0)))
       (or (= (r1 s) (- 1)) (and (live s (r1 s)) (> (e1 s) 0)))))
(define-fun token ((s State) (i Int) (r Int) (e Int)) Bool
  (and (slot i) (live s r) (= (root s i) r) (= (epoch s i) e)))
(define-fun update ((s State) (i Int) (r Int) (e Int)) State
  (ite (= i 0) (st (l0 s) (l1 s) r (r1 s) e (e1 s))
                 (st (l0 s) (l1 s) (r0 s) r (e0 s) e)))
(define-fun begin-ok ((s State) (i Int) (r Int)) Bool
  (and (slot i) (= (root s i) (- 1)) (live s r)))
(define-fun begin-step ((s State) (i Int) (r Int)) State
  (update s i r (+ (epoch s i) 1)))
(define-fun end-step ((s State) (i Int)) State (update s i (- 1) (epoch s i)))
(define-fun move-ok ((s State) (r Int)) Bool
  (and (live s r) (not (= (r0 s) r)) (not (= (r1 s) r))))
(define-fun move-step ((s State) (r Int)) State
  (st (and (l0 s) (not (= r 0))) (and (l1 s) (not (= r 1))) (r0 s) (r1 s) (e0 s) (e1 s)))
(define-fun suspend-ok ((s State)) Bool (and (= (r0 s) (- 1)) (= (r1 s) (- 1))))
(declare-const s State)
(declare-const t State)
(declare-const i Int)
(declare-const j Int)
(declare-const r Int)
(declare-const e Int)
(declare-const old Int)
; Initial state and all admitted state-changing operations preserve the invariant.
(push) (assert (not (inv (st true true (- 1) (- 1) 0 0)))) (check-sat) (pop)
(push) (assert (and (inv s) (begin-ok s i r) (not (inv (begin-step s i r))))) (check-sat) (pop)
(push) (assert (and (inv s) (token s i r e) (not (inv (end-step s i))))) (check-sat) (pop)
(push) (assert (and (inv s) (move-ok s r) (not (inv (move-step s r))))) (check-sat) (pop)
; Any admitted mutation is epoch-monotone on either slot.
(push)
(assert (and (inv s) (slot j)
  (or (and (begin-ok s i r) (= t (begin-step s i r)))
      (and (token s i r e) (= t (end-step s i)))
      (and (move-ok s r) (= t (move-step s r))))
  (< (epoch t j) (epoch s j))))
(check-sat) (pop)
; A new loan cannot authenticate any previously issued epoch for its slot.
(push) (assert (and (inv s) (begin-ok s i r) (<= old (epoch s i)) (token (begin-step s i r) i r old))) (check-sat) (pop)
; Releasing one loan cannot modify sibling token identity, or either epoch.
(push)
(assert (and (inv s) (token s i r e) (slot j) (not (= i j))
  (or (not (= (root (end-step s i) j) (root s j)))
      (not (= (epoch (end-step s i) j) (epoch s j)))
      (not (= (epoch (end-step s i) i) (epoch s i))))))
(check-sat) (pop)
; Move and suspension are forbidden while the relevant immutable loan is live.
(push) (assert (and (inv s) (token s i r e) (move-ok s r))) (check-sat) (pop)
(push) (assert (and (inv s) (token s i r e) (suspend-ok s))) (check-sat) (pop)
; Foreign-root and stale-generation release/read authorization is impossible.
(push) (assert (and (inv s) (token s i r e) (or (not (= r (root s i))) (not (= e (epoch s i)))))) (check-sat) (pop)
; Positive witnesses: same-root overlap, different-root independence, high epochs.
(push) (assert (and (inv s) (= s (st true true 0 0 4 9)) (token s 0 0 4) (token (end-step s 0) 1 0 9))) (check-sat) (pop)
(push) (assert (and (inv s) (= s (st true true 0 1 4 9)) (token s 0 0 4) (token s 1 1 9))) (check-sat) (pop)
(push) (assert (and (inv s) (= s (st true true (- 1) (- 1) 18446744073709551616 0)) (begin-ok s 0 0) (token (begin-step s 0 0) 0 0 18446744073709551617))) (check-sat) (pop)
; Mutants must admit counterexamples: drop root/epoch authentication, clear sibling,
; permit move/suspend during a loan, or reuse an old generation on begin.
(push) (assert (and (inv s) (slot i) (live s r) (= (epoch s i) e) (not (= (root s i) r)) (>= (root s i) 0))) (check-sat) (pop)
(push) (assert (and (inv s) (slot i) (live s r) (= (root s i) r) (not (= (epoch s i) e)))) (check-sat) (pop)
(push) (assert (and (inv s) (token s i r e) (slot j) (not (= i j)) (>= (root s j) 0))) (check-sat) (pop)
(push) (assert (and (inv s) (token s i r e) (live s r) (not (inv (move-step s r))))) (check-sat) (pop)
(push) (assert (and (inv s) (token s i r e))) (check-sat) (pop)
(push) (assert (and (inv s) (begin-ok s i r) (> (epoch s i) 0) (token (update s i r (epoch s i)) i r (epoch s i)))) (check-sat) (pop)
