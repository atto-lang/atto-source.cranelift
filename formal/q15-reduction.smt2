; Abstract Q15 reduction proof: exact integer sums of disjoint valid partitions.
; Not an implementation refinement or a proof of partition provenance.
(set-logic QF_LIA)
(define-fun lo ((n Int)) Int (* (- 1073709056) n))
(define-fun hi ((n Int)) Int (* 1073741824 n))
(define-fun valid ((n Int) (s Int)) Bool
  (and (<= 0 n) (<= n 65536) (<= (lo n) s) (<= s (hi n))))
(define-fun trunc ((s Int)) Int (ite (< s 0) (- (div (- s) 32768)) (div s 32768)))
(define-fun finish ((s Int)) Int
  (ite (< (trunc s) (- 32768)) (- 32768) (ite (> (trunc s) 32767) 32767 (trunc s))))
(declare-const a Int)
(declare-const b Int)
(declare-const c Int)
(declare-const x Int)
(declare-const y Int)
(declare-const z Int)
(define-fun admitted () Bool (and (valid a x) (valid b y) (valid c z) (<= (+ a b c) 65536)))
; Nonvacuity: an extremal valid reduction with three disjoint parts.
(push)
(assert (and admitted (= a 32768) (= b 32767) (= c 1) (= x (hi a)) (= y (hi b)) (= z (hi c))))
(check-sat)
(pop)
; Every intermediate of either binary reduction grouping is valid.
(push)
(assert (and admitted (not (and (valid (+ a b) (+ x y)) (valid (+ b c) (+ y z)) (valid (+ a b c) (+ x y z))))))
(check-sat)
(pop)
; Both groupings yield the same count and finish value.
(push)
(assert (and admitted (or (not (= (+ (+ a b) c) (+ a (+ b c)))) (not (= (finish (+ (+ x y) z)) (finish (+ x (+ y z))))))))
(check-sat)
(pop)
; All admitted sums fit signed 48-bit (including every intermediate by closure).
(push)
(assert (and (valid a x) (or (< x (- 140737488355328)) (> x 140737488355327))))
(check-sat)
(pop)
; All admitted sums lie within the exact binary64 integer range.
(push)
(assert (and (valid a x) (or (< x (- 9007199254740991)) (> x 9007199254740991))))
(check-sat)
(pop)
; Even two maximum signed-i16 products overflow signed 32-bit addition.
(push)
(assert (and (= a 1) (= b 1) (= x (hi a)) (= y (hi b)) (> (+ x y) 2147483647)))
(check-sat)
(pop)
; Signed 47 bits cannot represent the positive full-size extremum.
(push)
(assert (and (valid a x) (= a 65536) (= x (hi a)) (> x 70368744177663)))
(check-sat)
(pop)
; Finishing lanes separately loses fractional carry even without saturation.
(push)
(assert (and admitted (= a 1) (= b 1) (= c 0) (= x 16384) (= y 16384) (= z 0)
             (not (= (finish (+ x y z)) (+ (finish x) (finish y) (finish z))))))
(check-sat)
(pop)
; Finishing lanes separately also loses cancellation across saturation.
(push)
(assert (and admitted (= a 2) (= b 2) (= c 0) (= x 2147483648) (= y (- 2147418112)) (= z 0)
             (not (= (finish (+ x y z)) (+ (finish x) (finish y) (finish z))))))
(check-sat)
(pop)
; Signed pair addition lies strictly above INT32_MIN, and at most INT32_MAX+1.
(push)
(assert (and (valid 1 x) (valid 1 y) (or (<= (+ x y) (- 2147483648)) (> (+ x y) 2147483648))))
(check-sat)
(pop)
; A signed i32 wrapped pair can be corrected by replacing only INT32_MIN.
(define-fun pair () Int (+ x y))
(define-fun wrap32 () Int (ite (> pair 2147483647) (- pair 4294967296) pair))
(define-fun widen () Int (ite (= wrap32 (- 2147483648)) 2147483648 wrap32))
(push)
(assert (and (valid 1 x) (valid 1 y) (not (= widen pair))))
(check-sat)
(pop)
; A naive sign-extension of the wrapped pair fails for a realizable maximum.
(push)
(assert (and (= x (hi 1)) (= y (hi 1)) (not (= wrap32 pair))))
(check-sat)
(pop)
