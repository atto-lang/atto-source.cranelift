; Abstract serialized protocol: one revoker slot, at most one captured callback,
; any nonnegative number of carrier leases. No claim of Java refinement or liveness.
(set-logic QF_LIA)
(declare-const slot Bool)
(declare-const debt Bool)
(declare-const external Bool)
(declare-const closing Bool)
(declare-const retired Bool)
(declare-const leases Int)
(declare-const op Int)
(define-fun inv ((s Bool) (d Bool) (e Bool) (c Bool) (r Bool) (l Int)) Bool
  (and (>= l 0) (= d e) (not (and s e))
       (=> r (and c (not s) (not d) (not e) (= l 0)))))
(define-fun attach () Bool (and (= op 0) (not closing) (not retired) (not slot) (not external)))
(define-fun capture () Bool (and (= op 1) (not retired) slot))
(define-fun finish () Bool (and (= op 2) external))
(define-fun close () Bool (and (= op 3) (not closing)))
(define-fun retire () Bool (and (= op 4) closing (not retired) (not slot) (not debt) (= leases 0)))
(define-fun enter () Bool (and (= op 5) (not closing) (not retired)))
(define-fun leave () Bool (and (= op 6) (> leases 0)))
(define-fun accepted () Bool (or attach capture finish close retire enter leave))
(define-fun s2 () Bool (or attach (and slot (not capture))))
(define-fun d2 () Bool (or capture (and debt (not finish))))
(define-fun e2 () Bool (or capture (and external (not finish))))
(define-fun c2 () Bool (or closing close))
(define-fun r2 () Bool (or retired retire))
(define-fun l2 () Int (ite enter (+ leases 1) (ite leave (- leases 1) leases)))
; Initial state satisfies invariant independently of transition assumption.
(push)(assert (not (inv false false false false false 0)))(check-sat)(pop)
(assert (inv slot debt external closing retired leases))
; 2 induction, 3 rejection stutter, 4 no retirement with physical debt.
(push)(assert (not (inv s2 d2 e2 c2 r2 l2)))(check-sat)(pop)
(push)(assert (not accepted))(assert (or (distinct s2 slot) (distinct d2 debt) (distinct e2 external) (distinct c2 closing) (distinct r2 retired) (distinct l2 leases)))(check-sat)(pop)
(push)(assert r2)(assert (or s2 d2 e2 (> l2 0)))(check-sat)(pop)
; 5 captured authority and debt are published together; 6 callback return drains both.
(push)(assert capture)(assert (or s2 (not d2) (not e2)))(check-sat)(pop)
(push)(assert finish)(assert (or d2 e2))(check-sat)(pop)
; 7 close fences new authority; 8 callback return is one shot.
(push)(assert closing)(assert (or attach enter))(check-sat)(pop)
(push)(assert (not external))(assert finish)(check-sat)(pop)
; 9 close alone cannot discharge debt, 10 duplicate capture denied.
(push)(assert close)(assert (or (distinct d2 debt) (distinct e2 external) (distinct l2 leases)))(check-sat)(pop)
(push)(assert external)(assert capture)(check-sat)(pop)
; 11-15 nonvacuity witnesses, including close during captured revocation.
(push)(assert attach)(check-sat)(pop)
(push)(assert capture)(check-sat)(pop)
(push)(assert close)(assert external)(check-sat)(pop)
(push)(assert finish)(assert closing)(check-sat)(pop)
(push)(assert retire)(check-sat)(pop)
