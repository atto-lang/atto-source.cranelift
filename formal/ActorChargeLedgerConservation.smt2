; Five-category logical ledger; mathematical integers bounded by signed i64.
; Callback failures are pre-effect; callbacks cannot reenter the ledger.
; Atomic reference, not physical allocation, scheduler, or identity proof.
(set-logic QF_AUFLIA)
(define-fun max-i64 () Int 9223372036854775807)
(define-fun sum5 ((b (Array Int Int))) Int (+ (select b 0) (select b 1) (select b 2) (select b 3) (select b 4)))
(define-fun valid ((b (Array Int Int)) (t Int) (e Int) (l Int)) Bool
  (and (<= 0 l) (<= l max-i64) (<= 0 t) (<= t l) (= t e) (= t (sum5 b))
       (>= (select b 0) 0) (>= (select b 1) 0) (>= (select b 2) 0) (>= (select b 3) 0) (>= (select b 4) 0)))
(declare-const b (Array Int Int))
(declare-const t Int)
(declare-const e Int)
(declare-const l Int)
(declare-const k Int)
(declare-const n Int)
(declare-const reserve Bool)
(declare-const fault Bool)
(assert (valid b t e l))
(assert (and (<= 0 k) (< k 5) (<= (- max-i64) n) (<= n max-i64)))
(define-fun admit () Bool (and (>= n 0) (ite reserve (<= n (- l t)) (<= n (select b k)))))
(define-fun commit () Bool (and admit (not fault)))
(define-fun delta () Int (ite reserve n (- n)))
(define-fun nb () (Array Int Int) (ite commit (store b k (+ (select b k) delta)) b))
(define-fun nt () Int (ite commit (+ t delta) t))
(define-fun ne () Int (ite commit (+ e delta) e))
; 1 base, 2 induction, 3 fault atomicity, 4 rejection atomicity.
; Only five legal categories contribute to valid; initialize each explicitly.
; Avoid the constant-array extension rejected by older Z3 in QF_AUFLIA.
(define-fun zero5 () (Array Int Int) (store (store (store (store (store b 0 0) 1 0) 2 0) 3 0) 4 0))
(push)(assert (not (valid zero5 0 0 l)))(check-sat)(pop)
(push)(assert (not (valid nb nt ne l)))(check-sat)(pop)
(push)(assert fault)(assert (or (distinct nb b) (distinct nt t) (distinct ne e)))(check-sat)(pop)
(push)(assert (not admit))(assert (or (distinct nb b) (distinct nt t) (distinct ne e)))(check-sat)(pop)
; 5 other categories unchanged, 6 exact delta, 7 no negative amount admitted.
(declare-const j Int)
(push)(assert (and (<= 0 j) (< j 5) (distinct j k)))(assert (distinct (select nb j) (select b j)))(check-sat)(pop)
(push)(assert commit)(assert (or (distinct (select nb k) (+ (select b k) delta)) (distinct nt (+ t delta)) (distinct ne (+ e delta))))(check-sat)(pop)
(push)(assert (< n 0))(assert admit)(check-sat)(pop)
; 8 reserve never crosses limit; 9 refund cannot underflow selected category.
(push)(assert reserve)(assert admit)(assert (> (+ t n) l))(check-sat)(pop)
(push)(assert (not reserve))(assert admit)(assert (< (- (select b k) n) 0))(check-sat)(pop)
; 10 signed i64 bounds of actual addition/subtraction intermediates.
(push)(assert commit)(assert (or (< (+ t delta) 0) (> (+ t delta) max-i64) (< (+ (select b k) delta) 0) (> (+ (select b k) delta) max-i64)))(check-sat)(pop)
; 11-14 nonvacuity controls: full-capacity charge, refund, fault, denial.
(push)(assert reserve)(assert (= t 0))(assert (= n l))(assert (> n 0))(assert commit)(check-sat)(pop)
(push)(assert (not reserve))(assert (> n 0))(assert commit)(check-sat)(pop)
(push)(assert admit)(assert fault)(assert (> n 0))(check-sat)(pop)
(push)(assert reserve)(assert (= t l))(assert (> n 0))(assert (not admit))(check-sat)(pop)
