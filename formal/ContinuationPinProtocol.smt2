; Abstract single-continuation protocol, no implementation refinement claim.
; Atomic admission stages; one authenticated carrier; wake/STOP arbitration
; is an assumed exclusive claim. Queued tasks have no published receipt
; before commit. No fairness, destructor, capture or scheduler proof.
(set-logic QF_LIA)
(declare-const phase Int)
(declare-const frame Bool)
(declare-const pin Bool)
(declare-const wake Bool)
(declare-const receipt Bool)
(declare-const acquired Int)
(declare-const released Int)
(declare-const op Int)
; 0 empty, 1 allocated, 2 pinned, 3 reserved wake, 4 queued task,
; 5 published/parked, 6 WAKE claimed, 7 STOP claimed, 8 rollback,
; 9 rollback wake revoked, 10 rollback pin released, 11 claimed pin released,
; 12 frame retired receipt retained, 13 receipt settled, 14 rollback retired.
(define-fun invariant ((s Int) (f Bool) (p Bool) (w Bool) (r Bool) (a Int) (d Int)) Bool
  (and (<= 0 s 14) (<= 0 d a 1) (= (- a d) (ite p 1 0))
       (= f (or (<= 1 s 11)))
       (=> (or (<= 2 s 7)) p)
       (=> (or (= s 0) (= s 1) (<= 10 s 14)) (not p))
       (=> (or (= s 3) (= s 4) (= s 5)) w)
       (=> (or (<= 0 s 2) (= s 6) (= s 7) (<= 9 s 14)) (not w))
       (= r (or (<= 5 s 7) (= s 11) (= s 12)))
       (=> (or (= s 0) (= s 1)) (= a 0))
       (=> (or (<= 2 s 7) (<= 11 s 13)) (= a 1))
       (=> (or (= s 8) (= s 9)) (= d 0))
       (=> w p) (=> p f)))
; op 0 alloc, 1 retain, 2 reserve, 3 queue, 4 publish+park,
; 5 claim WAKE, 6 claim STOP, 7 release claimed pin, 8 scrub,
; 9 settle receipt, 10 abort, 11 revoke wake, 12 rollback release,
; 13 rollback scrub. Denied operations stutter.
(define-fun allowed-op ((op Int)) Bool
  (or (and (= op 0) (= phase 0))
      (and (= op 1) (= phase 1))
      (and (= op 2) (= phase 2) pin)
      (and (= op 3) (= phase 3) pin wake)
      (and (= op 4) (= phase 4) pin wake)
      (and (or (= op 5) (= op 6)) (= phase 5) receipt pin)
      (and (= op 7) (or (= phase 6) (= phase 7)) pin)
      (and (= op 8) (= phase 11) (not pin))
      (and (= op 9) (= phase 12) receipt (not frame))
      (and (= op 10) (<= 1 phase 4) (not receipt))
      (and (= op 11) (= phase 8))
      (and (= op 12) (= phase 9) (not wake))
      (and (= op 13) (= phase 10) (not pin) (not wake) (not receipt))))
(define-fun allowed () Bool (allowed-op op))
(define-fun fire ((k Int)) Bool (and allowed (= op k)))
(define-fun ns () Int
  (ite (fire 0) 1 (ite (fire 1) 2 (ite (fire 2) 3 (ite (fire 3) 4
  (ite (fire 4) 5 (ite (fire 5) 6 (ite (fire 6) 7 (ite (fire 7) 11
  (ite (fire 8) 12 (ite (fire 9) 13 (ite (fire 10) 8 (ite (fire 11) 9
  (ite (fire 12) 10 (ite (fire 13) 14 phase)))))))))))))))
(define-fun nf () Bool (ite (fire 0) true (ite (or (fire 8) (fire 13)) false frame)))
(define-fun np () Bool (ite (fire 1) true (ite (or (fire 7) (fire 12)) false pin)))
(define-fun nw () Bool (ite (fire 2) true (ite (or (fire 5) (fire 6) (fire 11)) false wake)))
(define-fun nr () Bool (ite (fire 4) true (ite (fire 9) false receipt)))
(define-fun na () Int (+ acquired (ite (fire 1) 1 0)))
(define-fun nd () Int (+ released (ite (and pin (or (fire 7) (fire 12))) 1 0)))
; Initial state and inductive safety under all admitted/denied transitions.
(push) (assert (not (invariant 0 false false false false 0 0))) (check-sat) (pop)
(assert (invariant phase frame pin wake receipt acquired released))
(push) (assert (not (invariant ns nf np nw nr na nd))) (check-sat) (pop)
; No publication or claim without live pin/receipt authority.
(push) (assert (fire 4)) (assert (not (and np nf nr))) (check-sat) (pop)
(push) (assert (or (fire 5) (fire 6))) (assert (not (and frame pin receipt))) (check-sat) (pop)
; Physical retirement requires no outstanding pin and no reserved wake.
(push) (assert frame) (assert (not nf)) (assert (or pin wake)) (check-sat) (pop)
; Scheduler receipt settlement follows physical retirement, never precedes it.
(push) (assert receipt) (assert (not nr)) (assert frame) (check-sat) (pop)
; Failed admission cannot publish a receipt during rollback.
(push) (assert (or (<= 8 phase 10) (= phase 14))) (assert nr) (check-sat) (pop)
; A second claim is denied after either authenticated claim wins.
(push) (assert (or (= phase 6) (= phase 7))) (assert (or (fire 5) (fire 6))) (check-sat) (pop)
; Denied operations leave all state and counts unchanged.
(push) (assert (not allowed)) (assert (or (distinct phase ns) (distinct frame nf) (distinct pin np) (distinct wake nw) (distinct receipt nr) (distinct acquired na) (distinct released nd))) (check-sat) (pop)
; Final retirement balances the successful acquire/release counts.
(push) (assert (or (= ns 13) (= ns 14))) (assert (distinct na nd)) (check-sat) (pop)
; Mutation controls: publication without pin, reclaim pinned frame, early
; receipt refund, duplicate settlement, rollback without wake revocation.
(push) (assert (= phase 1)) (assert (not (invariant 5 frame pin wake true acquired released))) (check-sat) (pop)
(push) (assert (= phase 6)) (assert (not (invariant 12 false pin wake receipt acquired released))) (check-sat) (pop)
(push) (assert (= phase 5)) (assert (not (invariant phase frame pin wake false acquired released))) (check-sat) (pop)
(push) (assert (= phase 11)) (assert (not (invariant phase frame pin wake receipt acquired (+ released 1)))) (check-sat) (pop)
(push) (assert (= phase 8)) (assert wake) (assert (not (invariant 10 frame false wake receipt acquired acquired))) (check-sat) (pop)
; Inspect actual transition outputs, not just admission predicates.
(push) (assert (fire 7)) (assert (or np (distinct nd (+ released 1)) (distinct na acquired) (not nr))) (check-sat) (pop)
(push) (assert (fire 12)) (assert (or np (distinct nd (+ released (ite pin 1 0))) (distinct na acquired) nr)) (check-sat) (pop)
(push) (assert (fire 10)) (assert (or (distinct np pin) (distinct nw wake) (distinct nf frame) (distinct na acquired) (distinct nd released) nr)) (check-sat) (pop)
(push) (assert (or (fire 5) (fire 6))) (assert (or nw (not np) (not nr) (distinct na acquired) (distinct nd released))) (check-sat) (pop)
(push) (assert (or (= phase 13) (= phase 14))) (assert allowed) (check-sat) (pop)
; Nonvacuity: each operation has a witness in the inductive state space.
(push) (assert (fire 0)) (check-sat) (pop)
(push) (assert (fire 1)) (check-sat) (pop)
(push) (assert (fire 2)) (check-sat) (pop)
(push) (assert (fire 3)) (check-sat) (pop)
(push) (assert (fire 4)) (check-sat) (pop)
(push) (assert (fire 5)) (check-sat) (pop)
(push) (assert (fire 6)) (check-sat) (pop)
(push) (assert (fire 7)) (check-sat) (pop)
(push) (assert (fire 8)) (check-sat) (pop)
(push) (assert (fire 9)) (check-sat) (pop)
(push) (assert (fire 10)) (check-sat) (pop)
(push) (assert (fire 11)) (check-sat) (pop)
(push) (assert (fire 12)) (check-sat) (pop)
(push) (assert (fire 13)) (check-sat) (pop)
; Rollback before pin acquisition and after acquisition both have witnesses.
(push) (assert (fire 12)) (assert (not pin)) (assert (= acquired 0)) (assert (= nd 0)) (check-sat) (pop)
(push) (assert (fire 12)) (assert pin) (assert (= acquired 1)) (assert (= nd 1)) (check-sat) (pop)
; Conditional bounded progress for one abstract continuation. Denied
; operations stutter and are not counted. WAKE/STOP delivery, scheduling
; and admission are external assumptions, not guarantees of this model.
(define-fun rank ((s Int)) Int
  (ite (= s 0) 9 (ite (= s 1) 8 (ite (= s 2) 7 (ite (= s 3) 6
  (ite (= s 4) 5 (ite (= s 5) 4 (ite (or (= s 6) (= s 7) (= s 8)) 3
  (ite (or (= s 9) (= s 11)) 2 (ite (or (= s 10) (= s 12)) 1 0))))))))))
(define-fun can-step () Bool
  (or (allowed-op 0) (allowed-op 1) (allowed-op 2) (allowed-op 3)
      (allowed-op 4) (allowed-op 5) (allowed-op 6) (allowed-op 7)
      (allowed-op 8) (allowed-op 9) (allowed-op 10) (allowed-op 11)
      (allowed-op 12) (allowed-op 13)))
; 37: The rank is bounded and is zero exactly at terminal retirement.
(push) (assert (or (< (rank phase) 0) (> (rank phase) 9)
  (distinct (= (rank phase) 0) (or (= phase 13) (= phase 14))))) (check-sat) (pop)
; 38: Every admitted operation strictly decreases the rank.
(push) (assert allowed) (assert (>= (rank ns) (rank phase))) (check-sat) (pop)
; 39: No abstract nonterminal deadlock, using the actual admission guards.
(push) (assert (> (rank phase) 0)) (assert (not can-step)) (check-sat) (pop)
; 40: Terminal states cannot admit another modeled operation.
(push) (assert (= (rank phase) 0)) (assert can-step) (check-sat) (pop)
; 41,42: The maximum initial rank and a live parked state are nonvacuous.
(push) (assert (= (rank phase) 9)) (assert (fire 0)) (check-sat) (pop)
(push) (assert (= phase 5)) (assert (= (rank phase) 4)) (assert can-step) (check-sat) (pop)
; 43: Rollback cannot carry a previously released pin before release stage.
(push) (assert (or (= phase 8) (= phase 9))) (assert (> released 0)) (check-sat) (pop)
