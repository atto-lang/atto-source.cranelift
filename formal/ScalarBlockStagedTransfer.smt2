; Two-phase edge transfer with reusable payload cells and separate scratch.
; Pointwise induction over arbitrary arity, bounded cell inventories.
; Atomic mathematical stores; no C/Java refinement or physical frame claim.
(set-logic QF_AUFLIA)
(declare-const payload Int)
(declare-const scratch Int)
(declare-const n Int)
(declare-const k Int)
(declare-const q Int)
(declare-const initial (Array Int Int))
(declare-const cells (Array Int Int))
(declare-const staged (Array Int Int))
(declare-const refs (Array Int Int))
(declare-const literal (Array Int Int))
(declare-const isLiteral (Array Int Bool))
(define-fun capacity () Bool (and (<= 0 n) (<= n payload) (<= n scratch) (<= 0 k) (<= k n)))
(define-fun step () Bool (and capacity (< k n)))
(define-fun valid-ref ((j Int)) Bool (or (select isLiteral j) (and (<= 0 (select refs j)) (< (select refs j) payload))))
(define-fun value ((m (Array Int Int)) (j Int)) Int (ite (select isLiteral j) (select literal j) (select m (select refs j))))
(define-fun next-stage () (Array Int Int) (store staged k (value initial k)))
(define-fun next-cell () (Array Int Int) (store cells k (select staged k)))
; 1: each stage and commit index is in both inventories.
(push)(assert step)(assert (or (< k 0) (>= k payload) (>= k scratch)))(check-sat)(pop)
; 2: progress remains within the selected edge arity.
(push)(assert step)(assert (not (and (> (+ k 1) k) (<= (+ k 1) n))))(check-sat)(pop)
; 3: previously staged values remain correct.
(push)(assert step)(assert (and (<= 0 q) (< q k)))(assert (= (select staged q) (value initial q)))(assert (distinct (select next-stage q) (value initial q)))(check-sat)(pop)
; 4: new staged value is the original operand, including a literal.
(push)(assert step)(assert (valid-ref k))(assert (distinct (select next-stage k) (value initial k)))(check-sat)(pop)
; 5: a staging write leaves every other scratch cell unchanged.
(push)(assert step)(assert (distinct q k))(assert (distinct (select next-stage q) (select staged q)))(check-sat)(pop)
; 6: commit preserves any previously committed destination.
(push)(assert step)(assert (and (<= 0 q) (< q k)))(assert (= (select cells q) (value initial q)))(assert (distinct (select next-cell q) (value initial q)))(check-sat)(pop)
; 7: commit reads the original operand from the completed scratch snapshot,
; regardless of whether its original payload cell has already been overwritten.
(push)(assert step)(assert (= (select staged k) (value initial k)))(assert (distinct (select next-cell k) (value initial k)))(check-sat)(pop)
; 8: any cell outside the destination arity is unchanged by each commit.
(push)(assert step)(assert (or (< q 0) (>= q n)))(assert (distinct (select next-cell q) (select cells q)))(check-sat)(pop)
; 9: termination covers every destination; no write required at arity zero.
(push)(assert capacity)(assert (= k n))(assert (and (<= 0 q) (< q n) (>= q k)))(check-sat)(pop)
; 10: a swap using staged original operands is exact despite overlap.
(push)(assert (and (= n 2) (>= payload 2) (>= scratch 2)))(assert (and (not (select isLiteral 0)) (not (select isLiteral 1)) (= (select refs 0) 1) (= (select refs 1) 0)))
(define-fun swap-stage () (Array Int Int) (store (store staged 0 (value initial 0)) 1 (value initial 1)))
(define-fun swap-result () (Array Int Int) (store (store initial 0 (select swap-stage 0)) 1 (select swap-stage 1)))
(assert (or (distinct (select swap-result 0) (select initial 1)) (distinct (select swap-result 1) (select initial 0))))(check-sat)(pop)
; 11: nonvacuity: repeated source plus literal can be staged with 3 cells.
(push)(assert (and (= n 3) (= payload 3) (= scratch 3) (= k 2) step (not (select isLiteral 0)) (not (select isLiteral 1)) (select isLiteral 2) (= (select refs 0) 0) (= (select refs 1) 0)))(check-sat)(pop)
; 12: negative control: an in-place swap destroys an original source.
(push)(assert (distinct (select initial 0) (select initial 1)))
(define-fun destructive-first () (Array Int Int) (store initial 0 (select initial 1)))
(define-fun destructive-final () (Array Int Int) (store destructive-first 1 (select destructive-first 0)))
(assert (distinct (select destructive-final 1) (select initial 0)))(check-sat)(pop)
; 13: negative control: skip a stage, then commit stale scratch.
(push)(assert step)(assert (distinct (select staged k) (value initial k)))(assert (distinct (select next-cell k) (value initial k)))(check-sat)(pop)
; 14: negative control: off-by-one destination overwrites the prefix.
(push)(assert step)(assert (> k 0))(assert (= q (- k 1)))(assert (= (select cells q) (value initial q)))(assert (= (select staged k) (value initial k)))(assert (distinct (select (store cells q (select staged k)) q) (value initial q)))(check-sat)(pop)
; 15: negative control: insufficient scratch capacity admits out-of-bounds stage.
(push)(assert (and (= n 2) (= payload 2) (= scratch 1) (= k 1)))(assert (>= k scratch))(check-sat)(pop)
