; Abstract synchronous scalar task frame, corresponding to #136.
; Inputs are copied i64 SSA values; no scheduler or non-Copy ownership model.
; The model assumes that parser/type admission and RHS evaluation are sound.
(set-logic QF_AUFLIA)
(declare-const caller (Array Int Int))
(declare-const frame (Array Int Int))
(declare-const capture_map (Array Int Int))
(declare-const bindings (Array Int Int))
(declare-const cap Int)
(declare-const n Int)
(declare-const capture_count Int)
(declare-const caller_count Int)
(declare-const target Int)
(declare-const observer Int)
(declare-const rhs Int)
(declare-const initial_capture Int)
(declare-const capture_index Int)
(declare-const fresh Bool)
(declare-const writable_local Bool)
(declare-const rhs_ok Bool)
(declare-const body_ok Bool)
(define-fun valid ((i Int)) Bool (and (<= 0 i) (< i n)))
(define-fun i64 ((x Int)) Bool (and (<= (- 9223372036854775808) x) (<= x 9223372036854775807)))
(define-fun admitted () Bool
 (and (< n cap) (or fresh (and writable_local (valid (select bindings target)) (>= (select bindings target) capture_count))) rhs_ok (i64 rhs)))
(define-fun next_frame () (Array Int Int) (ite admitted (store frame n rhs) frame))
(define-fun next_bindings () (Array Int Int) (ite admitted (store bindings target n) bindings))
(define-fun next_n () Int (ite admitted (+ n 1) n))
(define-fun published () Bool (and admitted body_ok))
; Local frame has no writeback to the caller, even when names shadow.
(define-fun next_caller () (Array Int Int) caller)
(assert (and (> cap 0) (<= 0 capture_count) (<= capture_count 8) (<= capture_count n) (<= n cap) (>= caller_count 0)))
; Initial capture step copies one valid caller slot into the frame.
(define-fun capture_admitted () Bool
 (and (<= 0 capture_index) (< capture_index capture_count)
      (<= 0 (select capture_map capture_index)) (< (select capture_map capture_index) caller_count)))
(define-fun captured_frame () (Array Int Int)
 (ite capture_admitted (store frame capture_index (select caller (select capture_map capture_index))) frame))
; Counterexamples: copy identity, fresh slot, preserved old slots, preserved
; unrelated binding, authority, failure atomicity, capacity, no publication on faults.
(push) (assert (and capture_admitted (distinct (select captured_frame capture_index) (select caller (select capture_map capture_index))))) (check-sat) (pop)
(push) (assert (and admitted (or (distinct (select next_bindings target) n) (distinct (select next_frame n) rhs) (not (< n next_n))))) (check-sat) (pop)
(push) (assert (and admitted (valid observer) (distinct (select next_frame observer) (select frame observer)))) (check-sat) (pop)
(push) (assert (and (distinct observer target) (distinct (select next_bindings observer) (select bindings observer)))) (check-sat) (pop)
(push) (assert (and admitted (not fresh) (or (not writable_local) (< (select bindings target) capture_count)))) (check-sat) (pop)
(push) (assert (and (not admitted) (or (distinct next_frame frame) (distinct next_bindings bindings) (distinct next_n n)))) (check-sat) (pop)
(push) (assert (> next_n cap)) (check-sat) (pop)
(push) (assert (and (or (not rhs_ok) (not body_ok)) published)) (check-sat) (pop)
(push) (assert (distinct (select next_caller observer) (select caller observer))) (check-sat) (pop)
; Satisfiable controls: successful local set, admitted capture, denied full
; frame, observable stale-slot clobber mutant, and eager-fault publication mutant.
(push) (assert (and admitted (not fresh) published)) (check-sat) (pop)
(push) (assert capture_admitted) (check-sat) (pop)
(push) (assert (and (= n cap) (not admitted))) (check-sat) (pop)
(push) (assert (and admitted (not fresh) (= observer (select bindings target)) (distinct rhs (select frame observer)) (distinct (select (store frame observer rhs) observer) (select frame observer)))) (check-sat) (pop)
(push) (assert (and (not rhs_ok) body_ok (< n cap) fresh (i64 rhs) (not published))) (check-sat) (pop)
