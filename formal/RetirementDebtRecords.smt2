; Arbitrarily many indexed retirement records; immutable owner/generation/size.
; Atomic operations; pre-effect refund faults; receipt identity is external.
; Pointwise induction: instantiate the pre-invariant at touched k and arbitrary j.
; No aggregate finite-sum, persistence, physical reclamation or liveness claim.
(set-logic QF_AUFLIA)
(declare-const sizes (Array Int Int))
(declare-const owners (Array Int Int))
(declare-const generations (Array Int Int))
(declare-const phases (Array Int Int))
(declare-const pending (Array Int Int))
(declare-const debts (Array Int Int))
(declare-const refunds (Array Int Int))
(declare-const removed (Array Int Bool))
(declare-const k Int)
(declare-const j Int)
(declare-const owner Int)
(declare-const generation Int)
(declare-const op Int) ; 0 receipt, 1 handoff, 2 deregister, 3 recover
(declare-const fault Bool)
(define-fun valid ((i Int) (p Int) (n Int) (d Int) (r Int) (x Bool)) Bool
  (and (>= (select sizes i) 0) (> (select owners i) 0) (> (select generations i) 0)
       (<= 0 p) (<= p 2) (>= n 0) (>= d 0) (>= r 0)
       (= (+ d r) (select sizes i)) (=> (< p 2) (= r 0))
       (=> (= p 2) (= d 0)) (=> (> p 0) (= n 0)) (=> x (> p 0))))
(assert (valid k (select phases k) (select pending k) (select debts k) (select refunds k) (select removed k)))
(assert (valid j (select phases j) (select pending j) (select debts j) (select refunds j) (select removed j)))
(define-fun p () Int (select phases k))
(define-fun n () Int (select pending k))
(define-fun d () Int (select debts k))
(define-fun r () Int (select refunds k))
(define-fun x () Bool (select removed k))
(define-fun auth () Bool (and (= owner (select owners k)) (= generation (select generations k))))
(define-fun receipt () Bool (and auth (= op 0) (= p 0) (> n 0)))
(define-fun handoff () Bool (and auth (= op 1) (= p 0) (= n 0)))
(define-fun deregister () Bool (and auth (= op 2) (> p 0) (not x)))
(define-fun recover () Bool (and auth (= op 3) (= p 1) (not fault)))
(define-fun pp () (Array Int Int) (store phases k (ite handoff 1 (ite recover 2 p))))
(define-fun pn () (Array Int Int) (store pending k (ite receipt (- n 1) n)))
(define-fun pd () (Array Int Int) (store debts k (ite recover 0 d)))
(define-fun pr () (Array Int Int) (store refunds k (ite recover (+ r d) r)))
(define-fun px () (Array Int Bool) (store removed k (or x deregister)))
; 1 arbitrary-record induction, 2 isolation of any distinct record.
(push)(assert (not (valid j (select pp j) (select pn j) (select pd j) (select pr j) (select px j))))(check-sat)(pop)
(push)(assert (distinct j k))(assert (or (distinct (select pp j) (select phases j)) (distinct (select pn j) (select pending j)) (distinct (select pd j) (select debts j)) (distinct (select pr j) (select refunds j)) (distinct (select px j) (select removed j))))(check-sat)(pop)
; 3 rejected identity is inert, 4 failed refund is inert.
(push)(assert (or (distinct owner (select owners k)) (distinct generation (select generations k))))(assert (or (distinct pp phases) (distinct pn pending) (distinct pd debts) (distinct pr refunds) (distinct px removed)))(check-sat)(pop)
(push)(assert (= op 3))(assert fault)(assert (or (distinct pp phases) (distinct pn pending) (distinct pd debts) (distinct pr refunds) (distinct px removed)))(check-sat)(pop)
; 5 handoff requires drained receipts, 6 no early deregistration.
(push)(assert handoff)(assert (> n 0))(check-sat)(pop)
(push)(assert deregister)(assert (= p 0))(check-sat)(pop)
; 7 exact successful refund, 8 no repeat, 9 no resurrection.
(push)(assert recover)(assert (or (distinct (select pd k) 0) (distinct (select pr k) (+ r d)) (distinct (select pp k) 2)))(check-sat)(pop)
(push)(assert (= p 2))(assert (or (distinct pd debts) (distinct pr refunds) (distinct pp phases)))(check-sat)(pop)
(push)(assert x)(assert (not (select px k)))(check-sat)(pop)
; 10 receipts cannot mutate debt or refund; 11 selected identity cannot affect sibling.
(push)(assert receipt)(assert (or (distinct pd debts) (distinct pr refunds) (distinct (select pn k) (- n 1))))(check-sat)(pop)
(push)(assert (distinct j k))(assert (= owner (select owners j)))(assert (= generation (select generations j)))(assert (distinct generation (select generations k)))(assert (or handoff receipt deregister recover))(check-sat)(pop)
; 12-15 witnesses.
(push)(assert recover)(assert x)(assert (> d 0))(assert (distinct j k))(assert (> (select debts j) 0))(check-sat)(pop)
(push)(assert handoff)(assert (> d 0))(check-sat)(pop)
(push)(assert (= op 3))(assert fault)(assert auth)(assert (= p 1))(assert (> d 0))(check-sat)(pop)
(push)(assert receipt)(assert (> n 1))(check-sat)(pop)
