; Abstract signed i64 guard transfer over backedges, calls and exceptional edges.
; Does not prove quotient computation or production compiler refinement.
(set-logic QF_BV)
(set-option :timeout 10000)
(declare-const n0 (_ BitVec 64))
(declare-const d0 (_ BitVec 64))
(declare-const n1 (_ BitVec 64))
(declare-const d1 (_ BitVec 64))
(declare-const normal Bool)
(define-fun safe ((n (_ BitVec 64)) (d (_ BitVec 64))) Bool
  (and (distinct d #x0000000000000000)
       (not (and (= n #x8000000000000000) (= d #xffffffffffffffff)))))
; Both SSA operands preserved across a call or loop edge.
(push) (assert (safe n0 d0)) (assert (= n1 n0)) (assert (= d1 d0))
(assert (not (safe n1 d1))) (check-sat) (pop)
; Numerator may change if preserved divisor is neither zero nor -1.
(push) (assert (safe n0 d0)) (assert (= d1 d0))
(assert (distinct d0 #xffffffffffffffff))
(assert (not (safe n1 d1))) (check-sat) (pop)
; Divisor may change if preserved numerator is not MIN and new divisor nonzero.
(push) (assert (safe n0 d0)) (assert (= n1 n0))
(assert (distinct n0 #x8000000000000000)) (assert (distinct d1 #x0000000000000000))
(assert (not (safe n1 d1))) (check-sat) (pop)
; Exceptional path requires its own recheck before joining a guarded normal path.
(push) (assert (= normal (safe n0 d0)))
(assert (=> normal (and (= n1 n0) (= d1 d0))))
(assert (=> (not normal) (safe n1 d1)))
(assert (not (safe n1 d1))) (check-sat) (pop)
; Feasible normal and recovery edges, including changed operands after recovery.
(push) (assert (= normal (safe n0 d0))) (assert normal)
(assert (= n1 n0)) (assert (= d1 d0)) (check-sat) (pop)
(push) (assert (= normal (safe n0 d0))) (assert (not normal))
(assert (safe n1 d1)) (assert (distinct d1 d0)) (check-sat) (pop)
; Mutant: stale guard across backedge that changes divisor.
(push) (assert (safe n0 d0)) (assert (= n1 n0)) (assert (distinct d1 d0))
(assert (not (safe n1 d1))) (check-sat) (pop)
; Mutant: preserve nonzero divisor fact but allow new numerator at -1.
(push) (assert (safe n0 d0)) (assert (= d1 d0)) (assert (distinct n1 n0))
(assert (not (safe n1 d1))) (check-sat) (pop)
; Mutant: nonzero new divisor alone is insufficient for preserved MIN numerator.
(push) (assert (safe n0 d0)) (assert (= n1 n0)) (assert (distinct d1 d0))
(assert (distinct d1 #x0000000000000000)) (assert (not (safe n1 d1))) (check-sat) (pop)
; Mutant: checked normal edge incorrectly licenses caught exception path.
(push) (assert (= normal (safe n0 d0))) (assert (not normal))
(assert (= n1 n0)) (assert (= d1 d0)) (assert (not (safe n1 d1))) (check-sat) (pop)
