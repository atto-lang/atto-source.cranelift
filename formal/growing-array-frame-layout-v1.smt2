; Abstract bounded growable i64 Array frame layout, not generated machine code.
(set-logic QF_BV)
(declare-const cap (_ BitVec 64))
(declare-const len (_ BitVec 64))
(declare-const budget (_ BitVec 64))
(declare-const j (_ BitVec 64))
(declare-const idx (_ BitVec 64))
(define-fun one () (_ BitVec 64) (_ bv1 64))
(define-fun two () (_ BitVec 64) (_ bv2 64))
(define-fun eight () (_ BitVec 64) (_ bv8 64))
(define-fun cells () (_ BitVec 64) (_ bv31 64))
(define-fun used () (_ BitVec 64) (bvsub (bvmul two cap) one))
(define-fun base () (_ BitVec 64) (bvsub cap one))
(define-fun next () (_ BitVec 64) (bvmul two cap))
(define-fun end () (_ BitVec 64) (bvadd used next))
(define-fun bytes () (_ BitVec 64) (bvmul end eight))
(define-fun invariant () Bool
  (and (or (= cap one) (= cap two) (= cap (_ bv4 64)) (= cap eight) (= cap (_ bv16 64)))
       (bvule len cap) (bvule (bvmul used eight) budget)
       (bvuge budget eight) (bvule budget (_ bv248 64))))
(define-fun grow () Bool
  (and invariant (= len cap) (distinct cap (_ bv16 64))
       (bvule bytes budget) (bvule end cells)))
; Current live region stays inside the charged fixed frame.
(push) (assert invariant) (assert (or (bvugt (bvadd base len) used) (bvugt used cells))) (check-sat) (pop)
; The admitted next layout re-establishes the capacity/charge invariant.
(push) (assert grow) (assert (or (distinct used (bvsub next one))
  (distinct end (bvsub (bvmul two next) one)) (bvugt (bvadd len one) next))) (check-sat) (pop)
; Every live copy source precedes the destination, which is in bounds.
(push) (assert grow) (assert (bvult j cap))
  (assert (or (bvuge (bvadd base j) used) (bvuge (bvadd used j) end)
              (bvuge (bvadd used j) cells))) (check-sat) (pop)
; Append after growth is within the new region and fixed frame.
(push) (assert grow) (assert (or (bvuge (bvadd used len) end) (bvuge (bvadd used len) cells))) (check-sat) (pop)
; Append without growth and admitted signed index accesses stay in bounds.
(push) (assert invariant) (assert (bvult len cap))
  (assert (or (bvuge (bvadd base len) used) (bvuge (bvadd base len) cells))) (check-sat) (pop)
(push) (assert invariant) (assert (bvsge idx (_ bv0 64))) (assert (bvslt idx len))
  (assert (or (bvuge (bvadd base idx) used) (bvuge (bvadd base idx) cells))) (check-sat) (pop)
; Widened arithmetic checks: charge multiplication and end addition cannot wrap.
(push) (assert invariant)
  (assert (distinct ((_ zero_extend 64) bytes)
      (bvmul ((_ zero_extend 64) end) (_ bv8 128)))) (check-sat) (pop)
(push) (assert invariant)
  (assert (distinct ((_ zero_extend 1) end)
      (bvadd ((_ zero_extend 1) used) ((_ zero_extend 1) next)))) (check-sat) (pop)
; Non-vacuity: exact final growth and legal last index.
(push) (assert grow) (assert (= cap eight)) (assert (= budget (_ bv248 64))) (check-sat) (pop)
(push) (assert invariant) (assert (= len cap)) (assert (= idx (bvsub len one))) (check-sat) (pop)
; Mutants: ignored budget, omitted cap bound, inclusive upper index, overlapping copy base.
(push) (assert invariant) (assert (= len cap)) (assert (distinct cap (_ bv16 64)))
  (assert (bvugt bytes budget)) (check-sat) (pop)
(push) (assert invariant) (assert (= len cap)) (assert (= cap (_ bv16 64)))
  (assert (bvugt end cells)) (check-sat) (pop)
(push) (assert invariant) (assert (= len cap)) (assert (= idx len))
  (assert (= (bvadd base idx) used)) (check-sat) (pop)
(push) (assert grow) (assert (bvult j cap))
  (assert (bvult (bvadd base j) used)) (check-sat) (pop)
