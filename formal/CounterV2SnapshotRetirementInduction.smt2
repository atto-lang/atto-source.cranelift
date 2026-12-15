; Counter V2: arbitrary finite lane count, abstract atomic transition induction.
; Counts: idle, readers, writers, detached receipts; lifecycle 0 live, 1 retiring, 2 reclaimed.
; Assumes STOP fences publication, release/cancel drains, and no new generation here.
; Does not establish scalar value provenance, fairness, memory ordering or production refinement.
(set-logic QF_LIA)
(declare-const n Int)
(declare-const l Int)
(declare-const i Int)
(declare-const r Int)
(declare-const w Int)
(declare-const d Int)
(declare-const a Int)
(define-fun inv ((life Int) (idle Int) (readers Int) (writers Int) (receipts Int)) Bool
  (and (> n 0) (<= 0 life) (<= life 2)
       (<= 0 idle) (<= 0 readers) (<= 0 writers) (<= 0 receipts)
       (= (+ idle readers writers receipts) n)
       (<= writers 1) (=> (= writers 1) (= readers 0))
       (=> (= life 2) (= idle n))))
; Actions: 0 stop, 1 reclaim, 2 read, 3 write, 4 detach,
; 5 release reader, 6 release writer, 7 publish, 8 cancel, 9 update.
(define-fun guard () Bool
  (or (and (= a 0) (= l 0))
      (and (= a 1) (= l 1) (= i n))
      (and (= a 2) (= l 0) (> i 0) (= w 0))
      (and (= a 3) (= l 0) (> i 0) (= (+ r w) 0))
      (and (= a 4) (= l 0) (> r 0))
      (and (= a 5) (< l 2) (> r 0))
      (and (= a 6) (< l 2) (> w 0))
      (and (= a 7) (= l 0) (> d 0))
      (and (= a 8) (< l 2) (> d 0))
      (and (= a 9) (= l 0) (> w 0))))
(define-fun nl () Int (ite (= a 0) 1 (ite (= a 1) 2 l)))
(define-fun ni () Int (+ i (ite (or (= a 2) (= a 3)) (- 1) (ite (or (= a 5) (= a 6) (= a 7) (= a 8)) 1 0))))
(define-fun nr () Int (+ r (ite (= a 2) 1 (ite (or (= a 4) (= a 5)) (- 1) 0))))
(define-fun nw () Int (+ w (ite (= a 3) 1 (ite (= a 6) (- 1) 0))))
(define-fun nd () Int (+ d (ite (= a 4) 1 (ite (or (= a 7) (= a 8)) (- 1) 0))))
(define-fun rank () Int (+ r w d))
(define-fun next-rank () Int (+ nr nw nd))
(assert (> n 0))
; Base for every positive n.
(push) (assert (not (inv 0 n 0 0 0))) (check-sat) (pop)
(assert (inv l i r w d))
; Every admitted atomic step preserves the invariant; denied actions stutter.
(push) (assert guard) (assert (not (inv nl ni nr nw nd))) (check-sat) (pop)
; No new acquisition, update, detach or publication after STOP.
(push) (assert (> l 0)) (assert guard)
       (assert (or (= a 2) (= a 3) (= a 4) (= a 7) (= a 9))) (check-sat) (pop)
; Reclaim requires all loans AND detached receipts drained.
(push) (assert guard) (assert (= a 1)) (assert (> rank 0)) (check-sat) (pop)
; Lifecycle never regresses.
(push) (assert guard) (assert (< nl l)) (check-sat) (pop)
; Every admitted retiring drain strictly decreases the nonnegative rank.
(push) (assert (= l 1)) (assert guard) (assert (not (= a 1)))
       (assert (not (= next-rank (- rank 1)))) (check-sat) (pop)
; Any retiring state with outstanding work has an enabled drain (existence, not fairness).
(push) (assert (= l 1)) (assert (> rank 0))
       (assert (not (or (> r 0) (> w 0) (> d 0)))) (check-sat) (pop)
; Nonvacuity at arbitrary large capacity and at reclaim.
(push) (assert (> n 1000000)) (assert (= l 0)) (assert (= a 2)) (assert guard) (check-sat) (pop)
(push) (assert (= a 1)) (assert guard) (check-sat) (pop)
; Negative controls: deliberately weaken guards, require counterexamples.
; Writer admitted with readers present.
(push) (assert (= l 0)) (assert (> i 0)) (assert (> r 0))
       (assert (= a 3)) (assert (not (inv nl ni nr nw nd))) (check-sat) (pop)
; Reclaim while a detached receipt survives.
(push) (assert (= l 1)) (assert (> d 0)) (assert (= a 1))
       (assert (not (inv nl ni nr nw nd))) (check-sat) (pop)
; Admit a read after STOP; the rank increases rather than drains.
(push) (assert (= l 1)) (assert (> i 0)) (assert (= w 0)) (assert (= a 2))
       (assert (> next-rank rank)) (check-sat) (pop)
