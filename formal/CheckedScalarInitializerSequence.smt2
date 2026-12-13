; Inductive checked +/- initializer sequence, arbitrary finite prefix length.
; Abstract sequential source and SSA transition; no compiler or JMM refinement.
(set-logic QF_AUFLIA)
(define-fun lo () Int (- 9223372036854775808))
(define-fun hi () Int 9223372036854775807)
(define-fun modulus () Int 18446744073709551616)
(define-fun in64 ((v Int)) Bool (and (<= lo v) (<= v hi)))
(define-fun raw ((sub Bool) (l Int) (r Int)) Int (ite sub (- l r) (+ l r)))
(define-fun wrap ((v Int)) Int (ite (< v lo) (+ v modulus) (ite (> v hi) (- v modulus) v)))
(declare-const k Int)
(declare-const l Int)
(declare-const r Int)
(declare-const q Int)
(declare-const sub Bool)
(declare-const a (Array Int Int))
(declare-const b (Array Int Int))
; -1 means no prior trap; otherwise the original trap index is retained.
(declare-const first Int)
(assert (and (>= k 2) (<= 0 l) (< l k) (<= 0 r) (< r k)
             (or (= first (- 1)) (and (<= 0 first) (< first k)))))
; Induction hypothesis: equal environments and equal prior first trap.
(assert (= a b))
(assert (and (in64 (select a l)) (in64 (select a r))))
(define-fun x () Int (raw sub (select a l) (select a r)))
(define-fun y () Int (raw sub (select b l) (select b r)))
(define-fun w () Int (wrap y))
(define-fun active () Bool (= first (- 1)))
(define-fun source-ok () Bool (and active (in64 x)))
(define-fun ssa-ok () Bool (and active (= y w)))
(define-fun sf () Int (ite active (ite source-ok (- 1) k) first))
(define-fun bf () Int (ite active (ite ssa-ok (- 1) k) first))
(define-fun sa () (Array Int Int) (ite source-ok (store a k x) a))
(define-fun ba () (Array Int Int) (ite ssa-ok (store b k w) b))
; 1. Signed range preserved by one correction, for any legal operands.
(push)(assert (not (in64 w)))(check-sat)(pop)
; 2. Success and overflow classification agree.
(push)(assert (distinct source-ok ssa-ok))(check-sat)(pop)
; 3. The first-trap index agrees after one transition.
(push)(assert (distinct sf bf))(check-sat)(pop)
; 4. Entire environments agree after one transition (induction step).
(push)(assert (distinct sa ba))(check-sat)(pop)
; 5. Successful append cannot alter any existing operand slot.
(push)(assert source-ok)(assert (distinct q k))(assert (distinct (select sa q) (select a q)))(check-sat)(pop)
; 6. New successful value is signed i64 and exact.
(push)(assert source-ok)(assert (or (not (in64 (select ba k))) (distinct (select ba k) x)))(check-sat)(pop)
; 7. Any prior failure freezes both state and first-trap identity.
(push)(assert (not active))(assert (or (distinct sa a) (distinct ba b) (distinct sf first) (distinct bf first)))(check-sat)(pop)
; 8. A newly failing initializer commits no slot.
(push)(assert active)(assert (not source-ok))(assert (or (distinct sa a) (distinct ba b)))(check-sat)(pop)
; Positive controls: a successful append, a newly trapping append, a prior trap.
(push)(assert source-ok)(check-sat)(pop)
(push)(assert active)(assert (not source-ok))(check-sat)(pop)
(push)(assert (not active))(check-sat)(pop)
; Mutation: skipping an unused, overflowing initializer.
(push)(assert active)(assert (distinct sf first))(check-sat)(pop)
; Mutation: committing wrapped results after an overflowing initializer.
(push)(assert active)(assert (not source-ok))(assert (distinct sa (store b k w)))(check-sat)(pop)
; Mutation: wrong destination overwrites an existing operand.
(push)(assert source-ok)(assert (distinct sa (store b l w)))(check-sat)(pop)
; Mutation: replacing prior first-trap identity with a later index.
(push)(assert (not active))(assert (distinct sf k))(check-sat)(pop)
; Mutation: substituting the wrong operand for the selected right operand.
(push)(assert source-ok)(assert (in64 (raw sub (select a l) (select a l))))
(assert (distinct x (raw sub (select a l) (select a l))))(check-sat)(pop)
