; Three resolved callable IDs, arbitrary directed edges, one independent effect bit.
; Repeat the same Boolean theorem for explicit suspend, runtime park and unresolved.
; Seed d_i includes direct effects and any unresolved external call for that bit.
; No proof of source-to-graph refinement or production worklist implementation.
(set-logic QF_UF)
(declare-const e00 Bool)
(declare-const e01 Bool)
(declare-const e02 Bool)
(declare-const e10 Bool)
(declare-const e11 Bool)
(declare-const e12 Bool)
(declare-const e20 Bool)
(declare-const e21 Bool)
(declare-const e22 Bool)
(declare-const d0 Bool)
(declare-const d1 Bool)
(declare-const d2 Bool)
(define-fun step0 ((a Bool) (b Bool) (c Bool)) Bool
  (or a (and e00 a) (and e01 b) (and e02 c)))
(define-fun step1 ((a Bool) (b Bool) (c Bool)) Bool
  (or b (and e10 a) (and e11 b) (and e12 c)))
(define-fun step2 ((a Bool) (b Bool) (c Bool)) Bool
  (or c (and e20 a) (and e21 b) (and e22 c)))
(define-fun a0 () Bool (step0 d0 d1 d2))
(define-fun a1 () Bool (step1 d0 d1 d2))
(define-fun a2 () Bool (step2 d0 d1 d2))
(define-fun b0 () Bool (step0 a0 a1 a2))
(define-fun b1 () Bool (step1 a0 a1 a2))
(define-fun b2 () Bool (step2 a0 a1 a2))
; 1. Two synchronous rounds already reach a fixed point on three nodes.
(push)
(assert (or (distinct b0 (step0 b0 b1 b2))
            (distinct b1 (step1 b0 b1 b2))
            (distinct b2 (step2 b0 b1 b2))))
(check-sat)
(pop)
; 2. The fixed point includes every seed.
(push)
(assert (or (and d0 (not b0)) (and d1 (not b1)) (and d2 (not b2))))
(check-sat)
(pop)
; 3. Least fixed point: any closed superset of the seeds includes the result.
(declare-const c0 Bool)
(declare-const c1 Bool)
(declare-const c2 Bool)
(push)
(assert (and (=> d0 c0) (=> d1 c1) (=> d2 c2)))
(assert (and (= c0 (step0 c0 c1 c2))
             (= c1 (step1 c0 c1 c2))
             (= c2 (step2 c0 c1 c2))))
(assert (or (and b0 (not c0)) (and b1 (not c1)) (and b2 (not c2))))
(check-sat)
(pop)
; 4. Mutation control: stopping after one hop is insufficient.
(push)
(assert (and e01 e12 (not e02) (not d0) (not d1) d2))
(assert (and b0 (not a0)))
(check-sat)
(pop)
