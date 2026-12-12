; Canonical Q31 accumulator merge over mathematical integers.
; Requires nonnegative counts and a combined count <= 65536.
; This establishes algebraic model properties, not machine/compiler refinement.
(set-logic QF_LIA)
(define-fun B () Int 2147483648)
(define-fun valid ((h Int) (r Int) (n Int)) Bool
 (and (<= 0 n) (<= n 65536) (<= 0 r) (< r B)
      (<= (* (- 2147483647) n) h) (<= h (* B n))
      (or (< h (* B n)) (= r 0))))
(define-fun carry ((r Int) (s Int)) Int (ite (>= (+ r s) B) 1 0))
(define-fun mh ((h Int) (r Int) (j Int) (s Int)) Int (+ h j (carry r s)))
(define-fun mr ((r Int) (s Int)) Int (- (+ r s) (* B (carry r s))))
(define-fun exact ((h Int) (r Int)) Int (+ (* B h) r))
(declare-const ah Int)(declare-const ar Int)(declare-const an Int)
(declare-const bh Int)(declare-const br Int)(declare-const bn Int)
(declare-const ch Int)(declare-const cr Int)(declare-const cn Int)
(assert (valid ah ar an))(assert (valid bh br bn))(assert (valid ch cr cn))
(assert (<= (+ an bn cn) 65536))
(define-fun ab-h () Int (mh ah ar bh br))
(define-fun ab-r () Int (mr ar br))
(define-fun bc-h () Int (mh bh br ch cr))
(define-fun bc-r () Int (mr br cr))
(define-fun left-h () Int (mh ab-h ab-r ch cr))
(define-fun left-r () Int (mr ab-r cr))
(define-fun right-h () Int (mh ah ar bc-h bc-r))
(define-fun right-r () Int (mr ar bc-r))
(define-fun count () Int (+ an bn cn))
; Both intermediate states and both final states remain admissible.
(push)(assert (not (valid ab-h ab-r (+ an bn))))(check-sat)(pop)
(push)(assert (not (valid bc-h bc-r (+ bn cn))))(check-sat)(pop)
(push)(assert (not (and (valid left-h left-r count) (valid right-h right-r count))))(check-sat)(pop)
; Both groupings preserve the exact sum and yield identical canonical limbs.
(push)(assert (distinct (exact left-h left-r) (+ (exact ah ar) (exact bh br) (exact ch cr))))(check-sat)(pop)
(push)(assert (distinct (exact right-h right-r) (+ (exact ah ar) (exact bh br) (exact ch cr))))(check-sat)(pop)
(push)(assert (or (distinct left-h right-h) (distinct left-r right-r)))(check-sat)(pop)
; Nonvacuity: zero and two carries are reachable; missing carry is wrong.
(push)(assert (= (+ (carry ar br) (carry ab-r cr)) 0))(check-sat)(pop)
(push)(assert (= (+ (carry ar br) (carry ab-r cr)) 2))(check-sat)(pop)
(push)(assert (distinct (exact (+ ah bh ch) left-r) (exact left-h left-r)))(check-sat)(pop)
