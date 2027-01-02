; Bilinear endpoint enclosure in mathematical integers; not an emitter proof.
(set-logic QF_NIA)
(set-option :timeout 5000)
(declare-const a Int)
(declare-const b Int)
(declare-const al Int)
(declare-const ah Int)
(declare-const bl Int)
(declare-const bh Int)
(assert (and (<= al a) (<= a ah) (<= bl b) (<= b bh)))
; A product cannot fall below every corner or above every corner.
(push)(assert (and (< (* a b) (* al bl)) (< (* a b) (* al bh)) (< (* a b) (* ah bl)) (< (* a b) (* ah bh))))(check-sat)(pop)
(push)(assert (and (> (* a b) (* al bl)) (> (* a b) (* al bh)) (> (* a b) (* ah bl)) (> (* a b) (* ah bh))))(check-sat)(pop)
; Controls: matching endpoints alone are insufficient, in both directions.
(push)(assert (= al (- 2)))(assert (= ah 3))(assert (= bl (- 2)))(assert (= bh 3))(assert (= a al))(assert (= b bh))(assert (< (* a b) (* al bl)))(assert (< (* a b) (* ah bh)))(check-sat)(pop)
(push)(assert (= al (- 3)))(assert (= ah 2))(assert (= bl (- 2)))(assert (= bh 3))(assert (= a al))(assert (= b bl))(assert (> (* a b) (* al bh)))(assert (> (* a b) (* ah bl)))(check-sat)(pop)
