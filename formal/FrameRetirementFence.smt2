; Abstract two-ticket frame retirement, arbitrary finite stack size.
; A selected frame has pin/cleanup tickets; rest counts other occupied cells.
; Assumes atomic authenticated operations, exact aggregate settlement and a
; correct full-stack preflight. Not a proof of actual scheduler or destructors.
(set-logic QF_LIA)
(declare-const n Int)
(declare-const i Int)
(declare-const pin Int)
(declare-const cleanup Int)
(declare-const rest Int)
(declare-const next Int)
(declare-const phase Int) ; 0 running, 1 parked, 2 cleanup, 3 retired
(declare-const op Int) ; 0 retain pin, 1 retain cleanup, 2 settle pin, 3 settle cleanup, 4 park, 5 resume, 6 enter cleanup, 7 retire
(declare-const presented Int)
(define-fun M () Int 18446744073709551615)
(define-fun occ ((x Int)) Int (ite (= x 0) 0 1))
(define-fun inv ((p Int) (c Int) (r Int) (t Int) (s Int)) Bool
  (and (<= 1 t M) (<= 0 p) (< p t) (<= 0 c) (< c t)
       (or (= p 0) (= c 0) (distinct p c))
       (<= 0 r (* 2 (- n 1))) (<= 0 s 3)
       (=> (= s 3) (= (+ (occ p) (occ c) r) 0))))
(define-fun count () Int (+ (occ pin) (occ cleanup) rest))
(define-fun allowed () Bool
  (or (and (= op 0) (= phase 0) (= pin 0) (< next M))
      (and (= op 1) (= phase 0) (= cleanup 0) (< next M))
      (and (= op 2) (or (= phase 0) (= phase 2)) (> pin 0) (= presented pin))
      (and (= op 3) (or (= phase 0) (= phase 2)) (> cleanup 0) (= presented cleanup))
      (and (= op 4) (= phase 0))
      (and (= op 5) (= phase 1))
      (and (= op 6) (= phase 1))
      (and (= op 7) (or (= phase 0) (= phase 2)) (= count 0))))
(define-fun np () Int (ite (and allowed (= op 0)) next (ite (and allowed (= op 2)) 0 pin)))
(define-fun nc () Int (ite (and allowed (= op 1)) next (ite (and allowed (= op 3)) 0 cleanup)))
(define-fun nt () Int (ite (and allowed (or (= op 0) (= op 1))) (+ next 1) next))
(define-fun ns () Int (ite allowed (ite (= op 4) 1 (ite (= op 5) 0 (ite (= op 6) 2 (ite (= op 7) 3 phase)))) phase))
(assert (and (>= n 1) (<= 0 i) (< i n)))
; Initial empty selected frame, other cells empty, fresh counter.
(push) (assert (not (inv 0 0 0 1 0))) (check-sat) (pop)
(assert (inv pin cleanup rest next phase))
; Induction under operations on this arbitrary selected frame.
(push) (assert (not (inv np nc rest nt ns))) (check-sat) (pop)
; Denied operation changes neither tickets, counter nor phase.
(push) (assert (not allowed)) (assert (or (distinct np pin) (distinct nc cleanup) (distinct nt next) (distinct ns phase))) (check-sat) (pop)
; Retirement cannot occur while any cell in this stack remains occupied.
(push) (assert (= op 7)) (assert (> count 0)) (assert allowed) (check-sat) (pop)
; Parked or cleanup phase cannot acquire new tickets.
(push) (assert (distinct phase 0)) (assert (or (= op 0) (= op 1))) (assert allowed) (check-sat) (pop)
; Stale/wrong ticket cannot settle selected pin; other kind is untouched.
(push) (assert (= op 2)) (assert (distinct presented pin)) (assert (distinct np pin)) (check-sat) (pop)
(push) (assert (= op 2)) (assert (distinct nc cleanup)) (check-sat) (pop)
; Fresh ticket is distinct from every previous minted ID (< next).
(declare-const old Int)
(push) (assert (and (> old 0) (< old next))) (assert allowed) (assert (or (= op 0) (= op 1))) (assert (= old (ite (= op 0) np nc))) (check-sat) (pop)
; An admitted retain writes exactly the fresh frontier and advances it once.
(push) (assert allowed) (assert (or (= op 0) (= op 1)))
(assert (or (distinct (ite (= op 0) np nc) next) (distinct nt (+ next 1)))) (check-sat) (pop)
; Admitted retain must be possible for each ticket kind (nonvacuity checked below).
; Exhaustion does not prevent exact settlement of a live ticket.
(push) (assert (= next M)) (assert (= phase 2)) (assert (> pin 0)) (assert (= op 2)) (assert (= presented pin)) (assert (or (not allowed) (distinct np 0) (distinct nt M))) (check-sat) (pop)
; Negative controls: omit other frames; omit exact token check; allow cleanup mint; wrap counter.
(push) (assert (= phase 0)) (assert (= pin 0)) (assert (= cleanup 0)) (assert (> rest 0)) (assert (not (inv pin cleanup rest next 3))) (check-sat) (pop)
(push) (assert (= phase 2)) (assert (> pin 0)) (assert (distinct presented pin)) (assert (not allowed)) (assert (= op 2)) (check-sat) (pop)
(push) (assert (= phase 2)) (assert (= pin 0)) (assert (< next M)) (assert (= op 0)) (assert (not allowed)) (check-sat) (pop)
(push) (assert (= next M)) (assert (not (inv pin cleanup rest 0 phase))) (check-sat) (pop)
; Both real acquisitions are reachable with a prior ID.
(push) (assert (and allowed (= op 0) (> next 1) (= np next))) (check-sat) (pop)
(push) (assert (and allowed (= op 1) (> next 1) (= nc next))) (check-sat) (pop)
