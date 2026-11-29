; Closed scalar Result/Option trap lowering: abstract selected-arm semantics.
; Assumes well-typed admission and checked evaluation of each expression.
; Status 0 denotes a successful i64; nonzero denotes a checked arithmetic fault.
; No proof of native instruction selection, allocation or general tagged ABI.
(set-logic QF_LIA)
(declare-const predicate_ok Bool)
(declare-const choose_left Bool)
(declare-const left_success Bool)
(declare-const left_payload_status Int)
(declare-const right_payload_status Int)
(declare-const left_value Int)
(declare-const right_value Int)
(declare-const fallback_status Int)
(declare-const fallback_value Int)
(declare-const prior_out Int)
(define-fun tag_ok () Bool (ite choose_left left_success (not left_success)))
(define-fun payload_status () Int (ite choose_left left_payload_status right_payload_status))
(define-fun payload_value () Int (ite choose_left left_value right_value))
; Source semantics: predicate, selected payload, then fallback only for Err.
(define-fun source_status () Int
 (ite (not predicate_ok) 3 (ite (distinct payload_status 0) payload_status (ite tag_ok 0 fallback_status))))
(define-fun source_out () Int
 (ite (= source_status 0) (ite tag_ok payload_value fallback_value) prior_out))
; Lowering: Choose selects a success expression or Seq(error, fallback).
(define-fun left_status () Int
 (ite left_success left_payload_status (ite (= left_payload_status 0) fallback_status left_payload_status)))
(define-fun right_status () Int
 (ite (not left_success) right_payload_status (ite (= right_payload_status 0) fallback_status right_payload_status)))
(define-fun lowered_status () Int (ite predicate_ok (ite choose_left left_status right_status) 3))
(define-fun lowered_value () Int
 (ite choose_left (ite left_success left_value fallback_value) (ite left_success fallback_value right_value)))
(define-fun lowered_out () Int (ite (= lowered_status 0) lowered_value prior_out))
(assert (and (<= 0 left_payload_status) (<= left_payload_status 2)
             (<= 0 right_payload_status) (<= right_payload_status 2)
             (<= 0 fallback_status) (<= fallback_status 2)))
; Search for counterexamples to status, value, and failure publication equivalence.
(push) (assert (distinct source_status lowered_status)) (check-sat) (pop)
(push) (assert (distinct source_out lowered_out)) (check-sat) (pop)
(push) (assert (and (distinct lowered_status 0) (distinct lowered_out prior_out))) (check-sat) (pop)
; A discarded Err payload fault must win over a successful fallback.
(push) (assert (and predicate_ok (not tag_ok) (distinct payload_status 0) (= fallback_status 0) (= lowered_status 0))) (check-sat) (pop)
; A successful Ok payload must not evaluate a faulting fallback.
(push) (assert (and predicate_ok tag_ok (= payload_status 0) (distinct fallback_status 0) (distinct lowered_status 0))) (check-sat) (pop)
; Unselected arm faults cannot affect a successful selected Ok payload.
(push) (assert (and predicate_ok tag_ok (= payload_status 0) (distinct (ite choose_left right_payload_status left_payload_status) 0) (distinct lowered_status 0))) (check-sat) (pop)
; Predicate failure has priority over any selected-arm outcome.
(push) (assert (and (not predicate_ok) (distinct lowered_status 3))) (check-sat) (pop)
; Nonvacuous success, eager Err fault, skipped fallback fault and mutant witness.
(push) (assert (and predicate_ok (not tag_ok) (= payload_status 0) (= fallback_status 0) (= lowered_status 0) (= lowered_out fallback_value))) (check-sat) (pop)
(push) (assert (and predicate_ok (not tag_ok) (= payload_status 1) (= fallback_status 0) (= lowered_status 1))) (check-sat) (pop)
(push) (assert (and predicate_ok tag_ok (= payload_status 0) (= fallback_status 2) (= lowered_status 0))) (check-sat) (pop)
(push) (assert (and predicate_ok (not tag_ok) (= payload_status 2) (= fallback_status 0) (distinct source_status fallback_status))) (check-sat) (pop)
