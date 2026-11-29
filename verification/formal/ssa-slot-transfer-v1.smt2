; Abstract straight-line Copy-i64 ownership arrow / SSA slot versioning.
; Candidate #245/#246. Assumes typed initialized source, distinct binding
; names, successful expression admission, and monotone slot numbering.
; Not a parser, Cranelift translation-validation, or allocation proof.
(set-logic QF_AUFLIA)
(declare-const slots (Array Int Int))
(declare-const n Int)
(declare-const cap Int)
(declare-const dst Int)
(declare-const src Int)
(declare-const old Int)
(declare-const literal Int)
(declare-const fresh Bool)
(declare-const dst_writable Bool)
(declare-const src_writable Bool)
(declare-const from_literal Bool)
(declare-const arrow Bool)
(define-fun valid_slot ((i Int)) Bool (and (<= 0 i) (< i n)))
(define-fun i64 ((v Int)) Bool (and (<= (- 9223372036854775808) v) (<= v 9223372036854775807)))
(define-fun rhs () Int (ite from_literal literal (select slots src)))
(define-fun admit () Bool
 (and (< n cap) (i64 rhs) (or fresh (and dst_writable (valid_slot dst) arrow))
      (or from_literal (and src_writable (valid_slot src) (or fresh (distinct src dst))))))
(define-fun next_slots () (Array Int Int) (ite admit (store slots n rhs) slots))
(define-fun next_n () Int (ite admit (+ n 1) n))
(define-fun next_dst () Int (ite admit n dst))
(assert (and (> cap 0) (<= 0 n) (<= n cap)))
; All admitted transitions preserve slot budget and assign a fresh version.
(push) (assert (and admit (or (> next_n cap) (distinct next_dst n) (not (< next_dst next_n))))) (check-sat) (pop)
; Arbitrary prior SSA slot remains immutable, including captured snapshots.
(push) (assert (and admit (valid_slot old) (distinct (select next_slots old) (select slots old)))) (check-sat) (pop)
; Copied source is read before rebinding; old source slot is unchanged.
(push) (assert (and admit (not from_literal) (or (distinct (select next_slots next_dst) (select slots src)) (distinct (select next_slots src) (select slots src))))) (check-sat) (pop)
; Literal transfer preserves the exact i64 payload.
(push) (assert (and admit from_literal (distinct (select next_slots next_dst) literal))) (check-sat) (pop)
; Rejected admission cannot publish new slot, binding, or value.
(push) (assert (and (not admit) (or (distinct next_slots slots) (distinct next_dst dst) (distinct next_n n)))) (check-sat) (pop)
; A set cannot acquire authority or use an invalid/self source.
(push) (assert (and admit (not fresh) (or (not dst_writable) (not arrow) (not (valid_slot dst)) (and (not from_literal) (= src dst))))) (check-sat) (pop)
(push) (assert (and admit (= n cap))) (check-sat) (pop)
(push) (assert (and admit (not (i64 (select next_slots next_dst))))) (check-sat) (pop)
; Nonvacuity: admitted set, full budget denial, clobbered old-slot mutant.
(push) (assert (and admit (not fresh) (not from_literal))) (check-sat) (pop)
(push) (assert (and (= n cap) (not admit))) (check-sat) (pop)
(push) (assert (and admit (not fresh) (= old dst) (distinct rhs (select slots old)) (distinct (select (store slots dst rhs) old) (select slots old)))) (check-sat) (pop)
; Nonvacuity: omitting the writable destination predicate admits a denied set.
(push) (assert (and (not fresh) (not dst_writable) (valid_slot dst) arrow from_literal (i64 literal) (< n cap) (not admit))) (check-sat) (pop)
