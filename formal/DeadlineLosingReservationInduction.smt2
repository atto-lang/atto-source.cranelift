; Abstract single deadline reservation, competing terminal winner and physical retirement.
; Gate transitions are atomic. Other physical debt is an arbitrary nonnegative integer.
; No scheduler refinement, callback liveness, exception or JVM memory-model claim.
(set-logic QF_LIA)
(declare-const terminal Bool)
(declare-const retired Bool)
(declare-const timer Int) ; 0 unreserved, 1 reserved, 2 settled
(declare-const other Int)
(declare-const debt Int)
(declare-const t2 Bool)
(declare-const r2 Bool)
(declare-const q2 Int)
(declare-const o2 Int)
(declare-const d2 Int)
(define-fun inv ((t Bool) (r Bool) (q Int) (o Int) (d Int)) Bool
  (and (<= 0 q) (<= q 2) (>= o 0)
       (= d (+ o (ite (= q 1) 1 0)))
       (=> (= q 2) t)
       (=> r (and t (= d 0)))))
(define-fun pre () Bool (inv terminal retired timer other debt))
(define-fun post () Bool (inv t2 r2 q2 o2 d2))
; Reservation and retirement claim share the gate. A competing winner may
; set terminal between reservation and the timer's CAS; the debt still remains.
(define-fun reserve () Bool
  (and (not terminal) (= timer 0) (= t2 terminal) (= r2 retired)
       (= q2 1) (= o2 other) (= d2 (+ debt 1))))
(define-fun terminal-win () Bool
  (and (not terminal) t2 (= r2 retired) (= q2 timer) (= o2 other) (= d2 debt)))
(define-fun settle () Bool
  (and terminal (= timer 1) t2 (= r2 retired) (= q2 2)
       (= o2 other) (= d2 (- debt 1))))
(define-fun claim () Bool
  (and terminal (not retired) (= debt 0) t2 r2
       (= q2 timer) (= o2 other) (= d2 debt)))
(define-fun other-release () Bool
  (and (> other 0) (= t2 terminal) (= r2 retired) (= q2 timer)
       (= o2 (- other 1)) (= d2 (- debt 1))))
(define-fun other-acquire () Bool
  (and (not terminal) (= t2 terminal) (= r2 retired) (= q2 timer)
       (= o2 (+ other 1)) (= d2 (+ debt 1))))
; Initial invariant for any nonnegative other debt.
(push)(assert (>= other 0))(assert (not (inv false false 0 other other)))(check-sat)(pop)
; Induction over every abstract transition, including a competing winner.
(push)(assert pre)(assert (or reserve terminal-win settle claim other-release other-acquire))(assert (not post))(check-sat)(pop)
; Losing the terminal CAS cannot remove a previously reserved receipt.
(push)(assert pre)(assert (= timer 1))(assert terminal-win)(assert (or (distinct q2 1) (< d2 1)))(check-sat)(pop)
; No claim while finalizer owns debt.
(push)(assert pre)(assert (= timer 1))(assert claim)(check-sat)(pop)
; A stale deadline cannot reserve after terminal retirement.
(push)(assert pre)(assert retired)(assert reserve)(check-sat)(pop)
; No double settlement.
(push)(assert pre)(assert (= timer 2))(assert settle)(check-sat)(pop)
; Nonvacuity: competing terminal winner with outstanding reservation.
(push)(assert pre)(assert (= timer 1))(assert terminal-win)(check-sat)(pop)
; Mutant: claim ignores timer debt, checks only other work.
(push)(assert pre)(assert terminal)(assert (not retired))(assert (= other 0))(assert (= timer 1))(assert t2)(assert r2)(assert (= q2 timer))(assert (= o2 other))(assert (= d2 debt))(assert (not post))(check-sat)(pop)
; Mutant: stale deadline reserves after retirement.
(push)(assert pre)(assert retired)(assert (= timer 0))(assert (= t2 terminal))(assert (= r2 retired))(assert (= q2 1))(assert (= o2 other))(assert (= d2 (+ debt 1)))(assert (not post))(check-sat)(pop)
; Mutant: settle twice, corrupting total debt.
(push)(assert pre)(assert (= timer 2))(assert t2)(assert (= r2 retired))(assert (= q2 2))(assert (= o2 other))(assert (= d2 (- debt 1)))(assert (not post))(check-sat)(pop)
