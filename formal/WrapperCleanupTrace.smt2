; Abstract two-owned-argument forwarding, LIFO cleanup on terminal paths.
; Model assumes each successful acquisition creates one distinct owned resource;
; leaf borrows both only until return/trap, cannot consume or suspend.
; Events: 1 attempt A, 2 attempt B, 3 invoke leaf, 4 drop B, 5 drop A.
(set-logic QF_LIA)
(declare-const fail-a Bool)
(declare-const fail-b Bool)
(declare-const fail-leaf Bool)
(declare-const value Int)
(declare-const sentinel Int)
(define-fun append ((trace Int) (event Int)) Int (+ (* 8 trace) event))
; Operational stages, with ownership recorded only after successful acquisition.
(define-fun own-a () Bool (not fail-a))
(define-fun own-b () Bool (and own-a (not fail-b)))
(define-fun s () Int (ite fail-a 1 (ite fail-b 2 (ite fail-leaf 3 0))))
(define-fun ta () Int (append 0 1))
(define-fun tb () Int (ite own-a (append ta 2) ta))
(define-fun tl () Int (ite own-b (append tb 3) tb))
(define-fun drop-b () Int (ite own-b 1 0))
(define-fun drop-a () Int (ite own-a 1 0))
(define-fun cleanup-b () Int (ite own-b (append tl 4) tl))
(define-fun trace () Int (ite own-a (append cleanup-b 5) cleanup-b))
(define-fun out () Int (ite (= s 0) value sentinel))
; Direct-call specification: precomputed traces 1, 125, 12345 (base 8).
(define-fun direct-trace () Int (ite fail-a 1 (ite fail-b 85 5349)))
(define-fun direct-status () Int (ite fail-a 1 (ite fail-b 2 (ite fail-leaf 3 0))))
(define-fun direct-out () Int (ite (or fail-a fail-b fail-leaf) sentinel value))
; 1: ordered acquisition, invocation, and reverse cleanup agree.
(push)
(assert (not (= trace direct-trace)))
(check-sat)
(pop)
; 2: status and publication agree.
(push)
(assert (or (not (= s direct-status)) (not (= out direct-out))))
(check-sat)
(pop)
; 3: every acquired resource is dropped exactly once, no unacquired drop.
(push)
(assert (or (not (= drop-a (ite fail-a 0 1))) (not (= drop-b (ite (or fail-a fail-b) 0 1)))))
(check-sat)
(pop)
; 4: terminal errors cannot publish the result.
(push)
(assert (and (not (= s 0)) (not (= out sentinel))))
(check-sat)
(pop)
; 5: no leaf after either acquisition fails.
(push)
(assert (and (or fail-a fail-b) own-b))
(check-sat)
(pop)
; 6: removing cleanup for A leaks on B failure.
(push)
(assert (and (not fail-a) fail-b (not (= trace tb))))
(check-sat)
(pop)
; 7: removing cleanup for B leaks on leaf trap.
(push)
(assert (and own-b fail-leaf (not (= trace (append tl 5)))))
(check-sat)
(pop)
; 8: reversing destruction order is observable.
(push)
(assert (and own-b (not (= trace (append (append tl 5) 4)))))
(check-sat)
(pop)
; 9: duplicate drop changes trace.
(push)
(assert (and own-a (not (= trace (append trace 5)))))
(check-sat)
(pop)
; 10: publishing before terminal success can expose the wrong output.
(push)
(assert (and (not (= s 0)) (not (= value sentinel)) (not (= out value))))
(check-sat)
(pop)
