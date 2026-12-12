; Abstract bounded growth metadata; no raw-pointer validity or native refinement claim.
(set-logic QF_LIA)
(declare-const len Int)
(declare-const cap Int)
(declare-const base Int)
(declare-const used Int)
(declare-const budget Int)
(define-fun required ((n Int)) Int
  (ite (<= n 1) 8 (ite (<= n 2) 24 (ite (<= n 4) 56 (ite (<= n 8) 120 (ite (<= n 16) 248 504))))))
(define-fun valid ((l Int) (c Int) (b Int) (u Int)) Bool
  (and (or (= c 1) (= c 2) (= c 4) (= c 8) (= c 16))
       (<= 0 l) (<= l c) (or (= c 1) (> (* 2 l) c))
       (= b (- c 1)) (= u (- (* 2 c) 1)) (<= (* 8 u) budget)))
(assert (and (<= 8 budget) (<= budget 248) (valid len cap base used)))
(define-fun full () Bool (= len cap))
(define-fun next () Int (* 2 cap))
(define-fun end () Int (+ used next))
(define-fun grow-ok () Bool (and (< cap 16) (<= end 31) (<= (* 8 end) budget)))
(define-fun admit () Bool (or (not full) grow-ok))
(define-fun grow () Bool (and full admit))
(define-fun nc () Int (ite grow next cap))
(define-fun nb () Int (ite grow used base))
(define-fun nu () Int (ite grow end used))
(define-fun nl () Int (ite admit (+ len 1) len))
(define-fun cell () Int (+ nb len))
; Independent minimum-budget admission classification for every next length.
(push)(assert (distinct admit (and (< len 16) (<= (required (+ len 1)) budget))))(check-sat)(pop)
; Post-state invariant and denial stutter.
(push)(assert (not (valid nl nc nb nu)))(check-sat)(pop)
(push)(assert (not admit))(assert (or (distinct nc cap) (distinct nb base) (distinct nu used) (distinct nl len)))(check-sat)(pop)
; Append cell lies in active region and its complete eight-byte word lies inside backing.
(push)(assert admit)(assert (or (< cell nb) (>= cell (+ nb nc)) (< cell 0) (>= cell 31) (> (* 8 (+ cell 1)) budget)))(check-sat)(pop)
; New backing region starts strictly beyond the old active region; copy fits in both.
(push)(assert grow)(assert (or (> (+ base cap) nb) (> (+ nb cap) nu) (> nu 31)))(check-sat)(pop)
; Capacity exhaustion is terminal for append; success increments length exactly once.
(push)(assert (= len 16))(assert admit)(check-sat)(pop)
(push)(assert admit)(assert (distinct nl (+ len 1)))(check-sat)(pop)
; Successful growth advances the base to the old used frontier, not into the old prefix.
(push)(assert grow)(assert (distinct nb used))(check-sat)(pop)
; Five nonvacuous admission witnesses, one at each minimum budget.
(push)(assert (= len 0))(assert (= budget 8))(assert admit)(check-sat)(pop)
(push)(assert (= len 1))(assert (= budget 24))(assert grow)(check-sat)(pop)
(push)(assert (= len 2))(assert (= budget 56))(assert grow)(check-sat)(pop)
(push)(assert (= len 4))(assert (= budget 120))(assert grow)(check-sat)(pop)
(push)(assert (= len 8))(assert (= budget 248))(assert grow)(check-sat)(pop)
