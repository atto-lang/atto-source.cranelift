; Abstract pure checked multiplication rewrite; endpoint enclosure is a separate theorem.
(set-logic QF_NIA)
(set-option :timeout 5000)
(declare-const a Int)(declare-const b Int)(declare-const c Int)
(define-fun fits ((x Int)) Bool (and (<= (- 2147483648) x) (<= x 2147483647)))
(define-fun ab () Int (* a b))
(define-fun bc () Int (* b c))
(define-fun left () Int (* ab c))
(define-fun right () Int (* a bc))
(assert (and (fits a) (fits b) (fits c)))
; Associativity under exact widened arithmetic.
(push)(assert (distinct left right))(check-sat)(pop)
; Both intermediate products and final results must be representable.
(push)(assert (and (fits ab) (fits bc) (fits left)))(assert (not (fits right)))(check-sat)(pop)
; Controls: zero must not mask an original intermediate trap or a new trap.
(push)(assert (= a 2147483647))(assert (= b 2))(assert (= c 0))(assert (not (fits ab)))(assert (fits bc))(assert (fits right))(check-sat)(pop)
(push)(assert (= a 0))(assert (= b 2))(assert (= c 2147483647))(assert (fits ab))(assert (not (fits bc)))(assert (fits left))(check-sat)(pop)
; Intermediate success alone does not imply final success.
(push)(assert (= a 46340))(assert (= b 46340))(assert (= c 2))(assert (fits ab))(assert (fits bc))(assert (not (fits left)))(check-sat)(pop)
