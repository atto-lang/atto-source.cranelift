; Abstract context-aggregation model. Does not prove AST identity or compiler coverage.
(set-logic QF_UF)
(declare-const a Bool)
(declare-const b Bool)
(declare-const c Bool)
(declare-const prior Bool)
(declare-const seen Bool)
(define-fun next () Bool (and (or (not seen) prior) a))
(define-fun permitted () Bool (and seen prior))
; A seen denial is sticky.
(push)(assert seen)(assert (not prior))(assert next)(check-sat)(pop)
; An absent observation cannot authorize a rewrite.
(push)(assert (not seen))(assert permitted)(check-sat)(pop)
; Every admitted context must have passed.
(push)(assert (distinct (and a b c) (and c b a)))(check-sat)(pop)
(push)(assert (and next b c))(assert (not (and a b c)))(check-sat)(pop)
; Defective last-context-wins and OR aggregation can authorize an earlier denial.
(push)(assert (not a))(assert b)(assert (distinct b (and a b)))(check-sat)(pop)
(push)(assert (not a))(assert b)(assert (distinct (or a b) (and a b)))(check-sat)(pop)
