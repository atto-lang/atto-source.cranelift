; Abstract arbitrary-length straight-line protected SSA prefix, not CFG/compiler refinement.
; n = number of definitions, k = count initialized, status 0 running/1 failed/2 complete.
; last = most recent successful result, incoming = result of current definition.
(set-logic QF_LIA)
(declare-const n Int)
(declare-const k Int)
(declare-const status Int)
(declare-const last Int)
(declare-const incoming Int)
(declare-const fallback Int)
(declare-const fault Bool)
(assert (> n 0))
(define-fun inv ((i Int) (s Int)) Bool
  (and (<= 0 i n) (or (and (= s 0) (< i n))
                     (and (= s 1) (< i n))
                     (and (= s 2) (= i n)))))
(define-fun advance () Bool (and (= status 0) (not fault)))
(define-fun next_k () Int (+ k (ite advance 1 0)))
(define-fun next_status () Int
  (ite (= status 0) (ite fault 1 (ite (= (+ k 1) n) 2 0)) status))
(define-fun next_last () Int (ite advance incoming last))
(define-fun publish () Int (ite (= next_status 2) next_last fallback))
; 1 Initial state valid for any positive n.
(push) (assert (not (inv 0 0))) (check-sat) (pop)
(assert (inv k status))
; 2 Inductive preservation for arbitrary n, k and event.
(push) (assert (not (inv next_k next_status))) (check-sat) (pop)
; 3 A failed definition does not initialize a slot or replace the last value.
(push) (assert (= status 0)) (assert fault)
(assert (or (distinct next_k k) (distinct next_last last) (distinct next_status 1))) (check-sat) (pop)
; 4 Terminal state is absorbing, regardless of later events.
(push) (assert (distinct status 0))
(assert (or (distinct next_status status) (distinct next_k k) (distinct next_last last))) (check-sat) (pop)
; 5 A successful running step initializes exactly one definition with its result.
(push) (assert (= status 0)) (assert (not fault))
(assert (or (distinct next_k (+ k 1)) (distinct next_last incoming))) (check-sat) (pop)
; 6 Completion from a running state requires the final successful definition.
(push) (assert (= status 0)) (assert (= next_status 2))
(assert (or fault (distinct (+ k 1) n))) (check-sat) (pop)
; 7 A failed region publishes fallback, never a partially initialized result.
(push) (assert (= next_status 1)) (assert (distinct publish fallback)) (check-sat) (pop)
; 8 Completion publishes the last successful value (incoming at first completion).
(push) (assert (= status 0)) (assert (= next_status 2))
(assert (distinct publish incoming)) (check-sat) (pop)
; Positive controls: failure after a nonempty prefix, and normal completion.
(push) (assert (= status 0)) (assert (> k 0)) (assert fault) (assert (= next_status 1)) (check-sat) (pop)
(push) (assert (= status 0)) (assert (not fault)) (assert (= (+ k 1) n)) (assert (= next_status 2)) (check-sat) (pop)
