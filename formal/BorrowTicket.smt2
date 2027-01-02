; Serialized reusable borrow slots, with generation and per-slot issuance tickets.
; Modes: 0 free, 1 shared, 2 exclusive. Phases: 0 active, 1 closing,
; 2 terminal, 3 initializing. No claim of concrete CAS or caller authentication.
(set-logic QF_LIA)
(define-fun GMAX () Int 2305843009213693951)
(define-fun TMAX () Int 18446744073709551615)
(declare-const g Int)
(declare-const p Int)
(declare-const x Int)
(declare-const y Int)
(declare-const u Int)
(declare-const v Int)
(declare-const token Int)
(declare-const ticket Int)
(declare-const act Int)
(define-fun inv ((g Int) (p Int) (x Int) (y Int) (u Int) (v Int)) Bool
 (and (<= 1 g) (<= g GMAX) (<= 0 p) (<= p 3)
      (<= 0 x) (<= x 2) (<= 0 y) (<= y 2)
      (<= 0 u) (<= u TMAX) (<= 0 v) (<= v TMAX)
      (=> (> x 0) (> u 0)) (=> (> y 0) (> v 0))
      (=> (= x 2) (= y 0)) (=> (= y 2) (= x 0))
      (=> (>= p 2) (and (= x 0) (= y 0)))
      (=> (= p 3) (and (= u 0) (= v 0)))))
(define-fun auth () Bool (= token g))
(define-fun ax () Bool (and auth (= p 0) (= x 0) (< u TMAX)
 (or (and (= act 0) (not (= y 2))) (and (= act 1) (= y 0)))))
(define-fun ay () Bool (and auth (= p 0) (= y 0) (< v TMAX)
 (or (and (= act 2) (not (= x 2))) (and (= act 3) (= x 0)))))
(define-fun rx () Bool (and auth (< p 2) (> x 0) (= ticket u) (= act 4)))
(define-fun ry () Bool (and auth (< p 2) (> y 0) (= ticket v) (= act 5)))
(define-fun close () Bool (and auth (= p 0) (= act 6)))
(define-fun clean () Bool (and auth (= p 1) (= x 0) (= y 0) (= act 7)))
(define-fun recycle () Bool (and auth (= p 2) (< g GMAX) (= act 8)))
(define-fun init () Bool (and auth (= p 3) (= act 9)))
(define-fun ng () Int (ite recycle (+ g 1) g))
(define-fun np () Int (ite close 1 (ite clean 2 (ite recycle 3 (ite init 0 p)))))
(define-fun nx () Int (ite ax (ite (= act 0) 1 2) (ite rx 0 x)))
(define-fun ny () Int (ite ay (ite (= act 2) 1 2) (ite ry 0 y)))
(define-fun nu () Int (ite recycle 0 (ite ax (+ u 1) u)))
(define-fun nv () Int (ite recycle 0 (ite ay (+ v 1) v)))
; 1 initial state
(push) (assert (not (inv 1 0 0 0 0 0))) (check-sat) (pop)
(assert (inv g p x y u v))
; 2 inductive invariant
(push) (assert (not (inv ng np nx ny nu nv))) (check-sat) (pop)
; 3 cleanup requires no live lease
(push) (assert clean) (assert (or (> x 0) (> y 0))) (check-sat) (pop)
; 4 no new lease while closing
(push) (assert (= p 1)) (assert (or ax ay)) (check-sat) (pop)
; 5 stale generation cannot change state
(push) (assert (not auth))
(assert (or (not (= ng g)) (not (= np p)) (not (= nx x)) (not (= ny y)) (not (= nu u)) (not (= nv v)))) (check-sat) (pop)
; 6 stale ticket cannot release current lease
(push) (assert (or (and rx (not (= ticket u))) (and ry (not (= ticket v))))) (check-sat) (pop)
; 7 issuance strictly increases ticket
(push) (assert (or (and ax (<= nu u)) (and ay (<= nv v)))) (check-sat) (pop)
; 8 exhaustion prohibits issuance
(push) (assert (or (and (= u TMAX) ax) (and (= v TMAX) ay))) (check-sat) (pop)
; 9 recycle changes generation, resets tickets only after drain
(push) (assert recycle) (assert (or (not (= ng (+ g 1))) (not (= nu 0)) (not (= nv 0)) (> x 0) (> y 0))) (check-sat) (pop)
; 10 ticket never decreases inside generation
(push) (assert (= ng g)) (assert (or (< nu u) (< nv v))) (check-sat) (pop)
; 11 positive control: same-generation slot can be reissued with new ticket
(push) (assert ax) (assert (> u 0)) (assert (= nu (+ u 1))) (check-sat) (pop)
; 12 mutant: ticket-blind release would clear a live newer borrow
(push) (assert auth) (assert (= p 0)) (assert (= act 4)) (assert (> x 0)) (assert (< ticket u)) (assert (not rx)) (check-sat) (pop)
; 13 mutant: admitting exclusive while shared lease held breaks invariant
(push) (assert (= p 0)) (assert (= x 0)) (assert (= y 1)) (assert (not (inv g p 2 y (+ u 1) v))) (check-sat) (pop)
; 14 mutant: cleanup before drain breaks invariant
(push) (assert (= p 1)) (assert (> x 0)) (assert (not (inv g 2 x y u v))) (check-sat) (pop)
