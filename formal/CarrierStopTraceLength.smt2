; Append to the exact shared CarrierStopQuiescenceRank.smt2 model.
; Shortest/longest abstract completion traces, not concrete scheduler latency.
; A complete trace has length rank(initial) - number of claims.
; The possible claim counts are all integers 0..min(initial q, initial p):
; take that many claims first, then choose the existing claim-free drain.
(define-fun credit ((s S)) Int (ite (<= (q s) (p s)) (q s) (p s)))
(define-fun shortest ((s S)) Int (- (rank s) (credit s)))
(define-fun claim-bit ((s S) (t S)) Int (ite (= t (claim s)) 1 0))
(define-fun fastest ((s S)) S (ite (> (credit s) 0) (claim s) (choose s)))
; Ten UNSAT obligations over the original transition relation.
(push) (assert (inv x)) (assert (< (shortest x) 0)) (check-sat) (pop)
(push) (assert (inv x)) (assert (not (= (= (shortest x) 0) (= (rank x) 0)))) (check-sat) (pop)
(push) (assert (inv x)) (assert (step x y)) (assert (> (+ (credit y) (claim-bit x y)) (credit x))) (check-sat) (pop)
(push) (assert (inv x)) (assert (step x y)) (assert (not (= (- (rank x) (rank y)) (+ 1 (claim-bit x y))))) (check-sat) (pop)
(push) (assert (inv x)) (assert (step x y)) (assert (or (> (shortest y) (shortest x)) (< (shortest y) (- (shortest x) 1)))) (check-sat) (pop)
(push) (assert (inv x)) (assert (> (rank x) 0)) (assert (not (and (step x (fastest x)) (inv (fastest x)) (= (shortest (fastest x)) (- (shortest x) 1))))) (check-sat) (pop)
(push) (assert (inv x)) (assert (> (credit x) 0)) (assert (not (and (step x (claim x)) (inv (claim x)) (= (credit (claim x)) (- (credit x) 1))))) (check-sat) (pop)
(push) (assert (inv x)) (assert (> (rank x) 0)) (assert (not (and (step x (choose x)) (inv (choose x)) (= (claim-bit x (choose x)) 0) (= (rank (choose x)) (- (rank x) 1))))) (check-sat) (pop)
; Trace ghost counters: initialize elapsed=claims=0, initial rank/credit from x.
(declare-const initial-rank Int)
(declare-const initial-credit Int)
(declare-const elapsed Int)
(declare-const claims Int)
(define-fun trace-inv ((s S) (n Int) (k Int)) Bool
 (and (>= n 0) (>= k 0) (<= k n) (= (+ n k (rank s)) initial-rank) (<= (+ k (credit s)) initial-credit)))
(push) (assert (inv x)) (assert (trace-inv x elapsed claims)) (assert (step x y))
 (assert (not (trace-inv y (+ elapsed 1) (+ claims (claim-bit x y))))) (check-sat) (pop)
(push) (assert (inv x)) (assert (trace-inv x elapsed claims)) (assert (= (rank x) 0))
 (assert (or (< elapsed (- initial-rank initial-credit)) (> elapsed initial-rank))) (check-sat) (pop)
; Two SAT controls: both routes are enabled at a state with claim credit;
; queue removal spends credit without reducing the shortest-path distance.
(push) (assert (inv x)) (assert (> (credit x) 0)) (assert (step x (claim x))) (assert (step x (choose x))) (check-sat) (pop)
(push) (assert (inv x)) (assert (> (credit x) 0)) (assert (step x (remove-own x)))
 (assert (= (shortest x) (shortest (remove-own x)))) (check-sat) (pop)
