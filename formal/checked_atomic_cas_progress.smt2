; Conditional progress of strong checked CAS in an abstract SC cell.
; Interference is a finite budget of external writes between observations and attempts.
; No fairness, wait-freedom, hardware, weak-memory, or compiler refinement claim.
(set-logic QF_LIA)
(set-option :timeout 10000)
(declare-const observed Int)
(declare-const current Int)
(declare-const writes Int)
(declare-const remaining Int)
(declare-const remaining_next Int)
(declare-const overflow Bool)
(declare-const success Bool)
(declare-const retry Bool)
(declare-const rejected Bool)
; Between observation and attempt, zero writes means unchanged value.
; If there were writes, the final value may still equal observed (ABA).
(define-fun pre () Bool
  (and (>= remaining 0) (>= writes 0) (<= writes remaining)
       (=> (= writes 0) (= current observed))))
; Overflow linearizes at the observation; a non-overflow strong CAS either
; succeeds when the observed value matches or retries at the new observation.
(define-fun transition () Bool
  (and pre
       (= rejected overflow)
       (= success (and (not overflow) (= current observed)))
       (= retry (and (not overflow) (distinct current observed)))
       (= remaining_next (- remaining writes))))
(echo "partition")
(push)(assert transition)
(assert (not (and (or rejected success retry) (not (and rejected success)) (not (and rejected retry)) (not (and success retry)))))
(check-sat)(pop)
(echo "retry_requires_interference")
(push)(assert transition)(assert retry)(assert (= writes 0))(check-sat)(pop)
(echo "retry_strict_rank_decrease")
(push)(assert transition)(assert retry)(assert (>= remaining_next remaining))(check-sat)(pop)
(echo "remaining_nonnegative")
(push)(assert transition)(assert (< remaining_next 0))(check-sat)(pop)
(echo "zero_budget_terminates_next_attempt")
(push)(assert transition)(assert (= remaining 0))(assert retry)(check-sat)(pop)
(echo "no_interference_checked_success")
(push)(assert transition)(assert (not overflow))(assert (= writes 0))(assert (not success))(check-sat)(pop)
(echo "retry_witness")
(push)(assert transition)(assert retry)(assert (= remaining 1))(check-sat)(pop)
(echo "aba_success_witness")
(push)(assert transition)(assert success)(assert (>= writes 2))(check-sat)(pop)
(echo "overflow_terminal_witness")
(push)(assert transition)(assert rejected)(assert (= writes 0))(check-sat)(pop)
(echo "spurious_failure_breaks_rank_mutation")
(push)(assert pre)(assert (not overflow))(assert (= writes 0))(assert retry)(assert (= remaining_next remaining))(check-sat)(pop)
