; Per-segment theorem for arbitrary finite ordered segment sequences.
; P is the total original length preceding a segment, L its length.
; Conservation extends by telescoping adjacent prefix sums, not by an OS model.
(set-logic QF_LIA)
(define-fun mn ((a Int) (b Int)) Int (ite (<= a b) a b))
(define-fun mx ((a Int) (b Int)) Int (ite (>= a b) a b))
(define-fun remain ((p Int) (l Int) (w Int)) Int (- l (mn l (mx 0 (- w p)))))
(define-fun consumed ((p Int) (l Int) (w Int)) Int (- l (remain p l w)))
(declare-const p Int)
(declare-const l Int)
(declare-const w Int)
(declare-const u Int)
(declare-const total Int)
(declare-const q Int)
(declare-const m Int)
(assert (and (>= p 0) (>= l 0) (>= w 0) (>= u 0) (<= (+ p l) total) (<= (+ w u) total) (>= q (+ p l)) (>= m 0) (<= (+ q m) total)))
; 1 bounds, 2 telescoping identity, 3 composition after prior prefix consumption.
(push)(assert (not (<= 0 (remain p l w) l)))(check-sat)(pop)
(push)(assert (distinct (consumed p l w) (- (mn w (+ p l)) (mn w p))))(check-sat)(pop)
(push)(assert (distinct (remain (mx 0 (- p w)) (remain p l w) u) (remain p l (+ w u))))(check-sat)(pop)
; 4 no later retirement while an earlier segment is retained.
(push)(assert (> (remain p l w) 0))(assert (> (consumed q m w) 0))(check-sat)(pop)
; 5 zero write, 6 whole sequence exhausted, 7 monotonicity.
(push)(assert (distinct (remain p l 0) l))(check-sat)(pop)
(push)(assert (distinct (remain p l total) 0))(check-sat)(pop)
(push)(assert (> (remain p l (+ w u)) (remain p l w)))(check-sat)(pop)
; 8 telescoping base; 9 total consumed at terminal prefix.
(push)(assert (distinct (mn w 0) 0))(check-sat)(pop)
(push)(assert (distinct (mn w total) w))(check-sat)(pop)
; witnesses: partial segment, later segment untouched, zero-length segment.
(push)(assert (and (> p 0) (> l 1) (> (remain p l w) 0) (> (consumed p l w) 0)))(check-sat)(pop)
(push)(assert (and (> l 0) (> m 0) (> (consumed p l w) 0) (= (remain q m w) m)))(check-sat)(pop)
(push)(assert (= l 0))(assert (= (remain p l w) 0))(check-sat)(pop)
