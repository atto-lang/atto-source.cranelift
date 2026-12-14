; Fixed-width AoSoA address geometry.
; This proof uses a concrete lane width (4) and scalar width (4 bytes).
; Thus all address equations are quantifier-free linear integer arithmetic.
; It proves planner geometry under cap <= 1,000,000; it does not prove
; allocator base alignment, borrow/lifetime safety, source admission or SIMD.
(set-logic QF_LIA)
(declare-const cap Int)
(declare-const i Int)
(declare-const j Int)
(declare-const f Int)
(declare-const g Int)
(define-fun lanes () Int 4)
(define-fun width () Int 4)
(define-fun tile-bytes () Int 48)
(define-fun tiles () Int (div (+ cap 3) 4))
(define-fun allocation () Int (* tiles tile-bytes))
(define-fun tile ((x Int)) Int (div x 4))
(define-fun lane ((x Int)) Int (mod x 4))
(define-fun address ((x Int) (field Int)) Int
  (+ (* (tile x) tile-bytes) (* field 16) (* (lane x) width)))
(define-fun separated ((x Int) (field Int) (y Int) (other Int)) Bool
  (or (<= (+ (address x field) width) (address y other))
      (<= (+ (address y other) width) (address x field))))
(assert (and (<= 1 cap) (<= cap 1000000)))

; 1. Every admitted cell is entirely inside its allocation.
(push)
(assert (and (<= 0 i) (< i cap) (<= 0 f) (< f 3)))
(assert (or (< (address i f) 0)
            (> (+ (address i f) width) allocation)))
(check-sat)
(pop)

; 2. Ceiling tile count contains every row and wastes fewer than four lanes.
(push)
(assert (or (< (* tiles lanes) cap)
            (>= (* tiles lanes) (+ cap lanes))))
(check-sat)
(pop)

; 3. Distinct logical (row, field) cells never overlap.
(push)
(assert (and (<= 0 i) (< i cap) (<= 0 j) (< j cap)
             (<= 0 f) (< f 3) (<= 0 g) (< g 3)
             (or (distinct i j) (distinct f g))))
(assert (not (separated i f j g)))
(check-sat)
(pop)

; 4. Every cell remains inside its own field column in its tile.
(push)
(assert (and (<= 0 i) (< i cap) (<= 0 f) (< f 3)))
(assert (or (< (lane i) 0) (>= (lane i) lanes)
            (> (+ (address i f) width)
               (+ (* (tile i) tile-bytes) (* (+ f 1) 16)))))
(check-sat)
(pop)

; 5. Concrete non-vacuity: five rows need two tiles; field 2, row 4 is byte 80.
(push)
(assert (= cap 5))
(assert (= tiles 2))
(assert (= allocation 96))
(assert (= (address 4 2) 80))
(check-sat)
(pop)

; 6. Floor-division allocation is too small for the last row/field.
(push)
(assert (= cap 5))
(assert (> (+ (address 4 2) width) (* (div cap lanes) tile-bytes)))
(check-sat)
(pop)
