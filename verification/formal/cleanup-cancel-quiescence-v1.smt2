; Abstract one-owner cleanup cancellation: cancellation requests do not release resources.
; Authenticated quiescence and atomic transitions are assumptions, not implementation results.
(set-logic QF_LIA)
(declare-const total Int)
(declare-const remaining Int)
(declare-const completed Int)
(declare-const epoch Int)
(declare-const ticket Int)
(declare-const active Bool)
(declare-const cancelled Bool)
(declare-const retired Bool)
(declare-const ce Int)
(declare-const ct Int)
(declare-const quiet Bool)
(declare-const fresh Int)
(declare-const op Int)
(define-fun cap () Int 9223372036854775807)
(define-fun inv ((n Int) (r Int) (d Int) (e Int) (t Int) (a Bool) (c Bool) (p Bool)) Bool
 (and (<= 0 n cap) (<= 0 r) (<= 0 d) (= (+ r d) n) (<= 0 e cap)
 (= t (+ d (ite a 1 0))) (<= 0 t n)
 (=> a (and (> r 0) (not p))) (=> c a) (=> p (and (= r 0) (not a)))))
(define-fun admit () Bool (and (= op 0) (not retired) (not active) (> remaining 0)))
(define-fun request () Bool (and (= op 1) active (= ce epoch) (= ct ticket)))
(define-fun settle () Bool (and (= op 2) active quiet (= ce epoch) (= ct ticket)))
(define-fun retire () Bool (and (= op 3) (not retired) (not active) (= remaining 0)))
(define-fun restart () Bool (and (= op 4) retired (< epoch cap) (<= 0 fresh cap)))
(define-fun n2 () Int (ite restart fresh total))
(define-fun r2 () Int (ite restart fresh (ite settle (- remaining 1) remaining)))
(define-fun d2 () Int (ite restart 0 (ite settle (+ completed 1) completed)))
(define-fun e2 () Int (ite restart (+ epoch 1) epoch))
(define-fun t2 () Int (ite restart 0 (ite admit (+ ticket 1) ticket)))
(define-fun a2 () Bool (or admit (and active (not settle))))
(define-fun c2 () Bool (and (not settle) (or cancelled request)))
(define-fun p2 () Bool (or retire (and retired (not restart))))
; initialization, independently of any pre-state.
(push)(assert (<= 0 fresh cap))(assert (not (inv fresh fresh 0 0 0 false false false)))(check-sat)(pop)
(assert (inv total remaining completed epoch ticket active cancelled retired))
; inductive preservation of inventory and token invariants.
(push)(assert (not (inv n2 r2 d2 e2 t2 a2 c2 p2)))(check-sat)(pop)
; cancellation cannot acknowledge or release an active lease.
(push)(assert request)(assert (or (not a2) (not c2) (distinct r2 remaining) (distinct d2 completed)))(check-sat)(pop)
; no settlement or release without actual quiescence.
(push)(assert (= op 2))(assert (not quiet))(assert (or settle (distinct a2 active) (distinct r2 remaining)))(check-sat)(pop)
; stale epoch or ticket cannot cancel or settle.
(push)(assert (or (= op 1) (= op 2)))(assert (or (distinct ce epoch) (distinct ct ticket)))(assert (or request settle (distinct a2 active) (distinct c2 cancelled) (distinct r2 remaining)))(check-sat)(pop)
; retirement cannot release pending work or an active callback.
(push)(assert retire)(assert (or active (> remaining 0)))(check-sat)(pop)
; restart strictly advances generation and installs new inventory atomically.
(push)(assert restart)(assert (or (<= e2 epoch) (distinct r2 fresh) (distinct t2 0) a2 c2 p2))(check-sat)(pop)
; a pending inactive inventory always has a ticket available.
(push)(assert (not active))(assert (> remaining 0))(assert (>= ticket cap))(check-sat)(pop)
; cancellation can remain pending indefinitely; no liveness guarantee.
(push)(assert active)(assert cancelled)(assert (= op 2))(assert (not quiet))(assert (= a2 active))(assert (= c2 cancelled))(check-sat)(pop)
; nonvacuity for valid quiescence, cancellation, restart and admission.
(push)(assert settle)(assert cancelled)(check-sat)(pop)
(push)(assert request)(assert (not cancelled))(check-sat)(pop)
(push)(assert restart)(assert (> fresh 0))(check-sat)(pop)
(push)(assert admit)(check-sat)(pop)
