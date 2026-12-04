; Reference protocol: a stable loan scan followed by atomic version-checked commit.
; Each table mutation advances a non-wrapping u64 version. A captured clear
; scan is useful only for the same version; check and commit share one lock.
; Abstracts the actual loan scan as clean0; does not prove a backend lock,
; scanner, snapshot capture, memory ordering, or implementation refinement.
(set-logic QF_BV)
(set-option :timeout 10000)
(declare-const v0 (_ BitVec 64))
(declare-const v1 (_ BitVec 64))
(declare-const clean0 Bool)
(declare-const clean1 Bool)
(declare-const mutate Bool)
(declare-const request Bool)
(define-fun maxv () (_ BitVec 64) #xffffffffffffffff)
(define-fun one () (_ BitVec 64) #x0000000000000001)
(define-fun mutation-ok () Bool (and mutate (distinct v0 maxv)))
(assert (= v1 (ite mutation-ok (bvadd v0 one) v0)))
(assert (=> (not mutation-ok) (= clean1 clean0)))
(define-fun admit () Bool (and request clean0 (= v0 v1)))
; A changed table invalidates captured version, even when it is still clean.
(push)
(assert mutation-ok) (assert (= v0 v1))
(check-sat) ; unsat
(pop)
; Commit cannot authorize a conflicting table.
(push)
(assert admit) (assert (not clean1))
(check-sat) ; unsat
(pop)
; Denied mutation at exhaustion leaves version and cleanliness unchanged.
(push)
(assert (= v0 maxv)) (assert mutate)
(assert (or (distinct v1 v0) (distinct clean1 clean0)))
(check-sat) ; unsat
(pop)
; Every successful version update strictly increases unsigned order.
(push)
(assert mutation-ok) (assert (not (bvugt v1 v0)))
(check-sat) ; unsat
(pop)
; A successful commit requires a request and a clear captured scan.
(push)
(assert admit) (assert (or (not request) (not clean0)))
(check-sat) ; unsat
(pop)
; Nonvacuity: clean unchanged table permits a commit.
(push)
(assert clean0) (assert (not mutate)) (assert request) (assert admit)
(check-sat) ; sat
(pop)
; Nonvacuity: mutation may introduce a conflict and deny a stale scan.
(push)
(assert clean0) (assert mutation-ok) (assert (not clean1))
(assert request) (assert (not admit))
(check-sat) ; sat
(pop)
; Mutant: omit version comparison.
(push)
(assert clean0) (assert mutation-ok) (assert (not clean1)) (assert request)
(assert (and request clean0))
(check-sat) ; sat
(pop)
; Mutant: split validation and commit, allowing an intervening mutation.
(push)
(assert clean0) (assert request) (assert mutation-ok) (assert (not clean1))
(assert (and request clean0 (= v0 v0)))
(check-sat) ; sat
(pop)
; Mutant: mutation changes table without changing version (independent relation).
(push)
(assert clean0) (assert (not mutate)) (assert request) (assert admit)
(declare-const rogue-clean Bool)
(assert (not rogue-clean))
(check-sat) ; sat
(pop)
