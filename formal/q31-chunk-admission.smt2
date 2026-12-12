; Full signed-i64 state admission for the Q31 chunk reference.
; All variables model mathematical integers constrained to the machine domain.
; The merge's output pointer is assumed valid and caller-owned. No concurrency claim.
(set-logic QF_LIA)
(define-fun B () Int 2147483648)
(define-fun L () Int (- 9223372036854775808))
(define-fun M () Int 9223372036854775807)
(define-fun i64 ((v Int)) Bool (and (<= L v) (<= v M)))
(define-fun n-ok ((n Int)) Bool (and (<= 0 n) (<= n 65536)))
(define-fun r-ok ((r Int)) Bool (and (<= 0 r) (< r B)))
(define-fun lo ((n Int)) Int (* (- 2147483647) n))
(define-fun hi ((n Int)) Int (* B n))
(define-fun spec-valid ((h Int) (r Int) (n Int)) Bool
 (and (n-ok n) (r-ok r) (<= (* B (lo n)) (+ (* B h) r)) (<= (+ (* B h) r) (* B (hi n)))))
(define-fun impl-valid ((h Int) (r Int) (n Int)) Bool
 (and (n-ok n) (r-ok r) (<= (lo n) h) (<= h (hi n)) (or (< h (hi n)) (= r 0))))
(declare-const ah Int)(declare-const ar Int)(declare-const an Int)
(declare-const bh Int)(declare-const br Int)(declare-const bn Int)
(declare-const oh Int)(declare-const orr Int)(declare-const on Int)
(assert (and (i64 ah) (i64 ar) (i64 an) (i64 bh) (i64 br) (i64 bn) (i64 oh) (i64 orr) (i64 on)))
(define-fun admit () Bool (and (impl-valid ah ar an) (impl-valid bh br bn) (<= an (- 65536 bn))))
(define-fun spec-admit () Bool (and (spec-valid ah ar an) (spec-valid bh br bn) (<= (+ an bn) 65536)))
(define-fun carry () Int (ite (>= (+ ar br) B) 1 0))
(define-fun nh () Int (+ ah bh carry))
(define-fun nr () Int (- (+ ar br) (* B carry)))
(define-fun nn () Int (+ an bn))
(define-fun out-h () Int (ite admit nh oh))
(define-fun out-r () Int (ite admit nr orr))
(define-fun out-n () Int (ite admit nn on))
; 1. Full-width validity equivalence.
(push)(assert (distinct (impl-valid ah ar an) (spec-valid ah ar an)))(check-sat)(pop)
; 2. Full-width admission equivalence, including combined count.
(push)(assert (distinct admit spec-admit))(check-sat)(pop)
; 3. Short circuit: once n/r checks pass, bound multiplications fit i64.
(push)(assert (and (n-ok an) (r-ok ar) (not (and (i64 (lo an)) (i64 (hi an))))))(check-sat)(pop)
; 4. Count comparison subtraction is safe after both states pass validation.
(push)(assert (and (impl-valid ah ar an) (impl-valid bh br bn) (not (i64 (- 65536 bn)))))(check-sat)(pop)
; 5. Every admitted machine arithmetic intermediate fits i64.
(push)(assert admit)(assert (not (and (i64 (+ ah bh)) (i64 nh) (i64 (+ ar br)) (i64 (* B carry)) (i64 nr) (i64 nn))))(check-sat)(pop)
; 6. Accepted output is canonical and exact.
(push)(assert admit)(assert (or (not (spec-valid out-h out-r out-n)) (distinct (+ (* B out-h) out-r) (+ (* B ah) ar (* B bh) br))))(check-sat)(pop)
; 7. Rejection preserves even arbitrary prior destination contents.
(push)(assert (not admit))(assert (or (distinct out-h oh) (distinct out-r orr) (distinct out-n on)))(check-sat)(pop)
; 8-10. Nonvacuity: empty internal identity, full count, denied combination.
(push)(assert admit)(assert (= an 0))(assert (= bn 0))(check-sat)(pop)
(push)(assert admit)(assert (= nn 65536))(assert (> an 0))(assert (> bn 0))(check-sat)(pop)
(push)(assert (impl-valid ah ar an))(assert (impl-valid bh br bn))(assert (not admit))(check-sat)(pop)
; 11. Missing upper-endpoint guard admits invalid canonical limb.
(push)(assert (and (n-ok an) (r-ok ar) (<= (lo an) ah) (<= ah (hi an)) (not (spec-valid ah ar an))))(check-sat)(pop)
; 12. Missing low sign guard admits invalid limb.
(push)(assert (and (n-ok an) (< ar B) (<= (lo an) ah) (<= ah (hi an)) (or (< ah (hi an)) (= ar 0)) (not (spec-valid ah ar an))))(check-sat)(pop)
; 13. Missing combined count guard permits an over-budget merge.
(push)(assert (and (impl-valid ah ar an) (impl-valid bh br bn) (not spec-admit)))(check-sat)(pop)
; 14. A rejection-time output write violates state preservation.
(push)(assert (not admit))(assert (distinct orr 0))(check-sat)(pop)
