; Two arbitrary uint64-bounded pools, one subject receipt plus fixed peer debt.
; Serialized atomic transitions; trusted allocate/failure/free/confirm events.
; Induction over reachable states from an invariant-admitted initial state.
; 0 absent, 1 reserved, 2 live, 3 freed, 4 confirmed, 5 quarantined.
(set-logic QF_LIA)
(define-fun M () Int 18446744073709551615)
(declare-const closed Bool)
(declare-const active Bool)
(declare-const gen Int)
(declare-const h Int)
(declare-const op Int) ; 0 reserve 1 allocate 2 fail 3 free 4 confirm 5 quarantine 6 refund 7 close
(declare-const target Int)
(declare-const cap0 Int)
(declare-const peer0 Int)
(declare-const n0 Int)
(declare-const p0 Int)
(declare-const r0 Int)
(declare-const select0 Bool)
(declare-const cap1 Int)
(declare-const peer1 Int)
(declare-const n1 Int)
(declare-const p1 Int)
(declare-const r1 Int)
(declare-const select1 Bool)
(define-fun phase-ok ((n Int) (p Int)) Bool
  (and (<= 0 n) (<= 0 p) (<= p 5) (= (= n 0) (= p 0))))
(define-fun inv ((a Bool) (g Int) (n0 Int) (n1 Int) (p0 Int) (p1 Int)) Bool
  (and (<= 0 g) (<= g M) (=> a (> g 0))
       (=> (not a) (and (= n0 0) (= n1 0)))
       (phase-ok n0 p0) (phase-ok n1 p1)
       (<= (+ peer0 n0) cap0) (<= (+ peer1 n1) cap1)))
(assert (and (<= 0 peer0) (<= 0 peer1) (<= cap0 M) (<= cap1 M)
             (<= 0 op) (<= op 7) (<= 0 target) (<= target 1)
             (<= 0 r0) (<= r0 M) (<= 0 r1) (<= r1 M)
             (=> (not select0) (= r0 0)) (=> (not select1) (= r1 0))
             (inv active gen n0 n1 p0 p1)))
(define-fun authentic () Bool (and active (= h gen)))
(define-fun reserve () Bool (and (= op 0) (not closed) (not active)
   (< gen M) (or select0 select1)
   (<= (+ peer0 r0) cap0) (<= (+ peer1 r1) cap1)))
(define-fun phase-next ((p Int)) Int
  (ite (and (= op 1) (= p 1)) 2
  (ite (and (= op 2) (= p 1)) 4
  (ite (and (= op 3) (= p 2)) 3
  (ite (and (= op 4) (= p 3)) 4
  (ite (and (= op 5) (or (= p 1) (= p 2) (= p 3))) 5 p))))))
(define-fun component () Bool (and authentic (<= 1 op) (<= op 5)
   (distinct (ite (= target 0) p0 p1) (phase-next (ite (= target 0) p0 p1)))))
(define-fun complete ((p Int)) Bool (or (= p 0) (= p 4)))
(define-fun refund () Bool (and (= op 6) authentic (complete p0) (complete p1)))
(define-fun close () Bool (= op 7))
(define-fun na () Bool (or reserve (and active (not refund))))
(define-fun ng () Int (ite reserve (+ gen 1) gen))
(define-fun nc () Bool (or closed close))
(define-fun nn0 () Int (ite reserve r0 (ite refund 0 n0)))
(define-fun np0 () Int (ite reserve (ite (> r0 0) 1 0) (ite refund 0 (ite (and component (= target 0)) (phase-next p0) p0))))
(define-fun nn1 () Int (ite reserve r1 (ite refund 0 n1)))
(define-fun np1 () Int (ite reserve (ite (> r1 0) 1 0) (ite refund 0 (ite (and component (= target 1)) (phase-next p1) p1))))
; Inductive invariant preservation
(push)
(assert (not (inv na ng nn0 nn1 np0 np1)))
(check-sat)
(pop)
; No admitted transition after generation exhaustion
(push)
(assert (and (= gen M) reserve))
(check-sat)
(pop)
; Denied operation is a stutter
(push)
(assert (and (not (or reserve component refund close)) (or (distinct active na) (distinct gen ng) (distinct closed nc) (distinct n0 nn0) (distinct n1 nn1) (distinct p0 np0) (distinct p1 np1))))
(check-sat)
(pop)
; Only authentic receipts can change physical phases or refund
(push)
(assert (and (or (not active) (distinct h gen)) (or component refund)))
(check-sat)
(pop)
; All components confirmed before refund
(push)
(assert (and refund (not (and (complete p0) (complete p1)))))
(check-sat)
(pop)
; Nonrefund physical transitions retain full vector charge
(push)
(assert (and component (or (distinct n0 nn0) (distinct n1 nn1))))
(check-sat)
(pop)
; Physical events affect only the selected pool
(push)
(assert (and component (or (and (= target 0) (distinct p1 np1)) (and (= target 1) (distinct p0 np0)))))
(check-sat)
(pop)
; Quarantined debt cannot disappear via accepted transition
(push)
(assert (and (or (= p0 5) (= p1 5)) (or refund (and (= p0 5) (distinct np0 5)) (and (= p1 5) (distinct np1 5)))))
(check-sat)
(pop)
; Closed admission is absorbing
(push)
(assert (and closed (or reserve (not nc))))
(check-sat)
(pop)
; Refund restores exactly peer debt
(push)
(assert (and refund (or (distinct nn0 0) (distinct nn1 0) na)))
(check-sat)
(pop)
; Live phase cannot appear without a charge
(push)
(assert (or (and (= np0 2) (= nn0 0)) (and (= np1 2) (= nn1 0))))
(check-sat)
(pop)
; Generation advances only on a reservation
(push)
(assert (and (not reserve) (distinct gen ng)))
(check-sat)
(pop)
; No live backing can be confirmed without the freed phase
(push)
(assert (or (and (= p0 2) (= np0 4)) (and (= p1 2) (= np1 4))))
(check-sat)
(pop)
; Feasibility: full-width all-pool reservation
(push)
(assert (and reserve (= cap0 M) (= cap1 M) (= peer0 0) (= peer1 0) (= r0 M) (= r1 M)))
(check-sat)
(pop)
; Feasibility: partial backing failure beside live resource
(push)
(assert (and component (= op 2) (= target 0) (= p0 1) (= p1 2)))
(check-sat)
(pop)
; Feasibility: refund after both physical confirmations
(push)
(assert (and refund (= p0 4) (= p1 4)))
(check-sat)
(pop)
; Feasibility: selected zero-charge receipt
(push)
(assert (and reserve (= r0 0) (= r1 0)))
(check-sat)
(pop)
; Fault witness: early refund would relinquish live debt
(push)
(assert (and authentic (= p0 2) (not (complete p0)) (= op 6)))
(check-sat)
(pop)
; Fault witness: stale identity with otherwise eligible free
(push)
(assert (and active (distinct h gen) (= op 3) (= p0 2) (= target 0)))
(check-sat)
(pop)
