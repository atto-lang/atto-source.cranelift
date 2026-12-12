; Abstract aggregate inspection close/replacement fence. Mathematical counters,
; finite positive generation ceiling M. Authenticated generation/operation input
; and atomic transition assumed; not a JVM refinement or progress theorem.
(set-logic QF_LIA)
(declare-const G Int)
(declare-const C Int)
(declare-const M Int)
(declare-const epoch Int)
(declare-const ticket Int)
(declare-const opened Bool)
(declare-const q Int)
(declare-const r Int)
(declare-const v Int)
(declare-const op Int)
; queued/running hold grants; revoked queued debt holds only a physical credit.
(define-fun inv ((e Int) (o Bool) (q Int) (r Int) (v Int)) Bool
  (and (> G 0) (> C 0) (> M 0) (<= 1 e) (<= e M)
       (>= q 0) (>= r 0) (>= v 0) (<= (+ q r) G)
       (<= (+ q r v) C) (or o (= (+ q r v) 0))))
; admit, start, queued timeout, finish, drain, reject queued, close, reopen,
; denied admission, running timeout. Receipt operations authenticate epoch.
(define-fun admit () Bool (and opened (= ticket epoch) (< (+ q r) G) (< (+ q r v) C)))
(define-fun pre () Bool
  (and (inv epoch opened q r v)
       (or (and (= op 0) admit)
           (and (= op 1) (= ticket epoch) (> q 0))
           (and (= op 2) (= ticket epoch) (> q 0))
           (and (= op 3) (= ticket epoch) (> r 0))
           (and (= op 4) (= ticket epoch) (> v 0))
           (and (= op 5) (= ticket epoch) (> q 0))
           (and (= op 6) opened (= (+ q r v) 0))
           (and (= op 7) (not opened) (< epoch M))
           (and (= op 8) (not admit))
           (and (= op 9) (= ticket epoch) (> r 0)))))
(define-fun en () Int (+ epoch (ite (= op 7) 1 0)))
(define-fun on () Bool (ite (= op 6) false (ite (= op 7) true opened)))
(define-fun qn () Int (+ q (ite (= op 0) 1 (ite (or (= op 1) (= op 2) (= op 5)) (- 1) 0))))
(define-fun rn () Int (+ r (ite (= op 1) 1 (ite (= op 3) (- 1) 0))))
(define-fun vn () Int (+ v (ite (= op 2) 1 (ite (= op 4) (- 1) 0))))
; Initialization and preservation, denied request, replacement, old receipt,
; close with debt, exhaustion and revoked debt conservation.
(push) (assert (> G 0)) (assert (> C 0)) (assert (> M 0)) (assert (not (inv 1 true 0 0 0))) (check-sat) (pop)
(push) (assert pre) (assert (not (inv en on qn rn vn))) (check-sat) (pop)
(push) (assert pre) (assert (= op 8)) (assert (or (distinct en epoch) (distinct on opened) (distinct qn q) (distinct rn r) (distinct vn v))) (check-sat) (pop)
(push) (assert pre) (assert (= op 7)) (assert (or (not on) (<= en epoch) (distinct (+ qn rn vn) 0))) (check-sat) (pop)
(push) (assert pre) (assert (distinct ticket epoch)) (assert (or (= op 0) (= op 1) (= op 2) (= op 3) (= op 4) (= op 5) (= op 9))) (check-sat) (pop)
(push) (assert pre) (assert (= op 6)) (assert (> (+ q r v) 0)) (check-sat) (pop)
(push) (assert pre) (assert (= epoch M)) (assert (= op 7)) (check-sat) (pop)
(push) (assert pre) (assert (= op 2)) (assert (or (distinct (+ qn rn vn) (+ q r v)) (distinct (+ qn rn) (- (+ q r) 1)))) (check-sat) (pop)
; Positive covers: replacement, capacity-only denial with revoked debt, stale grant denial.
(push) (assert pre) (assert (= op 7)) (check-sat) (pop)
(push) (assert pre) (assert (= op 8)) (assert opened) (assert (= ticket epoch)) (assert (< (+ q r) G)) (assert (= (+ q r v) C)) (assert (> v 0)) (check-sat) (pop)
(push) (assert pre) (assert (= op 8)) (assert opened) (assert (>= ticket 1)) (assert (< ticket epoch)) (assert (< (+ q r) G)) (assert (< (+ q r v) C)) (check-sat) (pop)
; Weakened guards: stale checked admission after closure, close with debt,
; missing cap, wrapped generation, stale receipt retires current debt.
(push) (assert (inv epoch opened q r v)) (assert (not opened)) (assert (= op 0)) (assert (not (inv en on qn rn vn))) (check-sat) (pop)
(push) (assert (inv epoch opened q r v)) (assert opened) (assert (> (+ q r v) 0)) (assert (= op 6)) (assert (not (inv en on qn rn vn))) (check-sat) (pop)
(push) (assert (inv epoch opened q r v)) (assert opened) (assert (= (+ q r v) C)) (assert (< (+ q r) G)) (assert (= op 0)) (assert (not (inv en on qn rn vn))) (check-sat) (pop)
(push) (assert (inv epoch opened q r v)) (assert (not opened)) (assert (= epoch M)) (assert (= op 7)) (assert (not (inv en on qn rn vn))) (check-sat) (pop)
(push) (assert (inv epoch opened q r v)) (assert opened) (assert (>= ticket 1)) (assert (< ticket epoch)) (assert (> r 0)) (assert (= op 3)) (assert (distinct rn r)) (check-sat) (pop)
