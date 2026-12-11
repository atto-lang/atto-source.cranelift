; Local preservation lemmas for parallel-copy scheduling.
; Pending destinations are unique. Source -1 denotes a separate saved value;
; other nonnegative source indices address the live array. -2 denotes literal 101.
; A ready destination is not referenced by any pending operand.
; The cycle break is a pointwise rewrite, not a global graph decomposition proof.
(set-logic QF_AUFLIA)
(declare-const d Int)
(declare-const j Int)
(declare-const r Int)
(declare-const target Int)
(declare-const live (Array Int Int))
(declare-const saved Int)
(declare-const pending Bool)
(define-fun operand ((a (Array Int Int)) (s Int) (t Int)) Int
  (ite (= s (- 1)) t (ite (= s (- 2)) 101 (select a s))))
(assert (and (>= d 0) (>= j 0) (>= r (- 2))))
(define-fun result () (Array Int Int) (store live d target))
; 1-3: safe destination update, peer preservation, pending source preservation.
(push)(assert (distinct (select result d) target))(check-sat)(pop)
(push)(assert (distinct j d))(assert (distinct (select result j) (select live j)))(check-sat)(pop)
(push)(assert pending)(assert (distinct r d))(assert (distinct (operand result r saved) (operand live r saved)))(check-sat)(pop)
; 4-6: saving an original source and redirecting all references preserves operands.
(define-fun redirect () Int (ite (= r d) (- 1) r))
(define-fun saved2 () Int (select live d))
(push)(assert (distinct r (- 1)))(assert (distinct (operand live redirect saved2) (operand live r saved)))(check-sat)(pop)
(push)(assert (= r d))(assert (distinct redirect (- 1)))(check-sat)(pop)
(push)(assert (distinct r d))(assert (distinct redirect r))(check-sat)(pop)
; 7-9: negative controls: overwriting a needed source, omitting redirection,
; and reusing a temporary while an operand still depends on it.
(push)(assert (= r d))(assert (distinct target (select live d)))(assert (distinct (operand result r saved) (operand live r saved)))(check-sat)(pop)
(push)(assert (= r d))(assert (distinct target (select live d)))(assert (distinct (operand result r saved2) (operand live r saved)))(check-sat)(pop)
(push)(assert (= r (- 1)))(assert (distinct saved saved2))(assert (distinct (operand live r saved2) (operand live r saved)))(check-sat)(pop)
