; Local proof obligations for arbitrary finite resolved-call graphs.
; Effects are three independent bits. A queue entry is unique per callable.
; This is an abstract transition proof, not a verification of Rust/C++/JS code.
(set-logic ALL)
(declare-const a (_ BitVec 3))
(declare-const b (_ BitVec 3))
(declare-const upper-a (_ BitVec 3))
(declare-const upper-b (_ BitVec 3))
(define-fun sub ((x (_ BitVec 3)) (y (_ BitVec 3))) Bool (= (bvand x y) x))
(define-fun count ((x (_ BitVec 3))) Int
  (+ (ite (= ((_ extract 0 0) x) #b1) 1 0)
     (ite (= ((_ extract 1 1) x) #b1) 1 0)
     (ite (= ((_ extract 2 2) x) #b1) 1 0)))
(define-fun joined () (_ BitVec 3) (bvor a b))
; 1. Relaxation never removes existing bits.
(push)
(assert (not (sub a joined)))
(check-sat)
(pop)
; 2. Each changed row gains at least one bit and at most three.
(push)
(assert (distinct a joined))
(assert (or (< (- (count joined) (count a)) 1)
            (> (- (count joined) (count a)) 3)))
(check-sat)
(pop)
; 3. Soundness: if an upper solution contains both inputs and is closed
; on the caller->callee edge, the relaxation stays below that solution.
(push)
(assert (and (sub a upper-a) (sub b upper-b) (sub upper-b upper-a)))
(assert (not (sub joined upper-a)))
(check-sat)
(pop)
; 4. Processing an edge makes it satisfied, including self-edges.
(push)
(assert (not (sub b joined)))
(check-sat)
(pop)
; Aggregate over a complete pop: g newly acquired bits, k new enqueues.
; Each enqueue is paid for by a strict row increase, hence 0 <= k <= g.
; potential = remaining bits + pending entries. It drops on each pop.
(declare-const n Int)
(declare-const remaining Int)
(declare-const q Int)
(declare-const g Int)
(declare-const k Int)
(push)
(assert (and (>= n 0) (<= 0 remaining (* 3 n)) (<= 1 q n)
             (<= 0 g remaining) (<= 0 k g) (<= (+ (- q 1) k) n)))
(define-fun next-remaining () Int (- remaining g))
(define-fun next-q () Int (+ (- q 1) k))
(assert (or (< next-remaining 0) (< next-q 0)
            (>= (+ next-remaining next-q) (+ remaining q))))
(check-sat)
(pop)
; 6. Initial potential bounds all pops by 4*n (including initial queue).
(declare-const pops Int)
(push)
(assert (and (>= n 0) (<= 0 remaining (* 3 n))
             (<= 0 q n) (>= pops 0)
             (<= (+ pops remaining q) (* 4 n))))
(assert (> pops (* 4 n)))
(check-sat)
(pop)
; 7. Negative control: allowing unearned enqueues can break the ranking.
(push)
(assert (and (= n 2) (= remaining 3) (= q 1) (= g 0) (= k 1)))
(assert (>= (+ (- remaining g) (- q 1) k) (+ remaining q)))
(check-sat)
(pop)
; 8. Negative control: ignoring a callee's bit can violate edge closure.
(push)
(assert (= a #b000))
(assert (= b #b010))
(assert (not (sub b a)))
(check-sat)
(pop)
