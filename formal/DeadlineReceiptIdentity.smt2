; Pointwise receipt identity for an arbitrary finite slot array.
; A selected slot is charged alongside fixed sibling debt; atomic operations only.
; Not a transport authentication, weak-memory, aggregate-array cardinality or runtime proof.
(set-logic QF_AUFLIA)
(declare-const n Int)
(declare-const gmax Int)
(declare-const i Int)
(declare-const k Int)
(declare-const ticketSlot Int)
(declare-const ticketGen Int)
(declare-const ticketOwner Int)
(declare-const newOwner Int)
(declare-const op Int)
(declare-const closed Bool)
(declare-const phase (Array Int Int))
(declare-const gen (Array Int Int))
(declare-const owner (Array Int Int))
(declare-const siblings Int)
(declare-const debt Int)
(define-fun inrange ((j Int)) Bool (and (<= 0 j) (< j n)))
(define-fun charge ((p Int)) Int (ite (or (= p 1) (= p 2)) 1 0))
; 0 idle, 1 live, 2 retired receipt due, 3 exhausted.
(define-fun slot ((p Int) (g Int) (o Int)) Bool
  (and (<= 0 p 3) (<= 0 g gmax)
       (=> (= p 0) (and (< g gmax) (= o 0)))
       (=> (or (= p 1) (= p 2)) (and (> g 0) (> o 0)))
       (=> (= p 3) (and (= g gmax) (= o 0)))))
(define-fun p () Int (select phase i))
(define-fun g () Int (select gen i))
(define-fun o () Int (select owner i))
(assert (and (> n 0) (> gmax 0) (>= siblings 0)
             (slot p g o) (slot (select phase k) (select gen k) (select owner k))
             (= debt (+ siblings (charge p)))))
(define-fun authenticated () Bool
  (and (= ticketSlot i) (= ticketGen g) (= ticketOwner o)))
(define-fun reserve () Bool
  (and (= op 0) (inrange i) (not closed) (= p 0) (> newOwner 0)))
(define-fun retire () Bool
  (and (= op 1) (inrange i) (= p 1) authenticated))
(define-fun settle () Bool
  (and (= op 2) (inrange i) (= p 2) authenticated))
(define-fun enabled () Bool (or reserve retire settle))
(define-fun p2 () Int (ite reserve 1 (ite retire 2 (ite settle (ite (= g gmax) 3 0) p))))
(define-fun g2 () Int (+ g (ite reserve 1 0)))
(define-fun o2 () Int (ite reserve newOwner (ite settle 0 o)))
(define-fun phase2 () (Array Int Int) (ite enabled (store phase i p2) phase))
(define-fun gen2 () (Array Int Int) (ite enabled (store gen i g2) gen))
(define-fun owner2 () (Array Int Int) (ite enabled (store owner i o2) owner))
(define-fun debt2 () Int (+ debt (ite reserve 1 0) (- (ite settle 1 0))))
; 1-3: selected and arbitrary pointwise induction, debt equation.
(push)(assert (not (slot (select phase2 i) (select gen2 i) (select owner2 i))))(check-sat)(pop)
(push)(assert (not (slot (select phase2 k) (select gen2 k) (select owner2 k))))(check-sat)(pop)
(push)(assert (distinct debt2 (+ siblings (charge (select phase2 i)))))(check-sat)(pop)
; 4-6: each identity coordinate is independently necessary.
(push)(assert (or retire settle))(assert (distinct ticketSlot i))(check-sat)(pop)
(push)(assert (or retire settle))(assert (distinct ticketGen g))(check-sat)(pop)
(push)(assert (or retire settle))(assert (distinct ticketOwner o))(check-sat)(pop)
; 7-12: denial, exact noninterference, no double settlement, generation,
; no premature refund, terminal admission closed but valid settlement remains.
(push)(assert (not (inrange i)))(assert enabled)(check-sat)(pop)
(push)(assert (distinct i k))(assert (or (distinct (select phase2 k) (select phase k)) (distinct (select gen2 k) (select gen k)) (distinct (select owner2 k) (select owner k))))(check-sat)(pop)
(push)(assert (distinct p 2))(assert settle)(check-sat)(pop)
(push)(assert (or (< g2 g) (> g2 gmax)))(check-sat)(pop)
(push)(assert retire)(assert (distinct debt2 debt))(check-sat)(pop)
(push)(assert closed)(assert (or reserve (and (= op 2) (inrange i) (= p 2) authenticated (not settle))))(check-sat)(pop)
; 13-16: nonvacuity at identity alias, final generation, retirement and close.
(push)(assert (and (inrange i) (inrange k) (distinct i k) (= p 2) (= (select phase k) 2) (= g (select gen k)) (= o (select owner k)) (= ticketSlot k) (= ticketGen g) (= ticketOwner o) (= op 2) (not enabled)))(check-sat)(pop)
(push)(assert (and settle (= g gmax) (= p2 3) (= o2 0)))(check-sat)(pop)
(push)(assert (and retire (= p2 2) (= debt2 debt)))(check-sat)(pop)
(push)(assert (and closed settle (= debt2 (- debt 1))))(check-sat)(pop)
