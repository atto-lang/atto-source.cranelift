; Same-allocation same-stride field geometry. Mathematical integers.
; Indices and field lanes are nonempty half-open intervals.
(set-logic QF_LIA)
(declare-const s Int)
(declare-const o Int)
(declare-const w Int)
(declare-const p Int)
(declare-const q Int)
(declare-const lo Int)
(declare-const hi Int)
(declare-const l Int)
(declare-const h Int)
(declare-const i Int)
(declare-const j Int)
(declare-const x Int)
(declare-const y Int)
(declare-const bi Int)
(declare-const bj Int)
(define-fun index-disjoint () Bool (or (<= hi l) (<= h lo)))
(define-fun lane-disjoint () Bool (or (<= (+ o w) p) (<= (+ p q) o)))
(define-fun disjoint () Bool (or index-disjoint lane-disjoint))
(assert (and (> s 0) (>= o 0) (> w 0) (<= (+ o w) s) (>= p 0) (> q 0) (<= (+ p q) s)
             (<= 0 lo) (< lo hi) (<= 0 l) (< l h)))
; Abstraction of equal positive-stride addresses: distinct index starts
; are separated by at least one stride. Equal indices share their start.
(assert (and (=> (< i j) (<= (+ bi s) bj)) (=> (> i j) (<= (+ bj s) bi)) (=> (= i j) (= bi bj))))
(define-fun overlap-witness () Bool (and (<= lo i) (< i hi) (<= l j) (< j h)
    (<= o x) (< x (+ o w)) (<= p y) (< y (+ p q)) (= (+ bi x) (+ bj y))))
; No common byte if the implementation declares disjointness.
(push)(assert disjoint)(assert overlap-witness)(check-sat)(pop)
; An alias implies same index and same offset.
(push)(assert overlap-witness)(assert (or (distinct i j) (distinct x y)))(check-sat)(pop)
; Completeness: if neither interval pair is disjoint, maxima give a witness.
(define-fun wi () Int (ite (> lo l) lo l))
(define-fun wx () Int (ite (> o p) o p))
(push)(assert (not disjoint))(assert (not (and (<= lo wi) (< wi hi) (<= l wi) (< wi h) (<= o wx) (< wx (+ o w)) (<= p wx) (< wx (+ p q)))))(check-sat)(pop)
; Adjacent cells are disjoint; no wrapping permitted by abstract arithmetic.
(push)(assert (= hi l))(assert (not disjoint))(check-sat)(pop)
(push)(assert (= (+ o w) p))(assert (not disjoint))(check-sat)(pop)
; Non-vacuity: overlapping byte, disjoint index, disjoint field lanes.
(push)(assert overlap-witness)(assert (not disjoint))(check-sat)(pop)
(push)(assert index-disjoint)(assert (not lane-disjoint))(check-sat)(pop)
(push)(assert lane-disjoint)(assert (not index-disjoint))(check-sat)(pop)
