; Advisory carrier ranking arithmetic, shared by Rust and Cranelift.
; Separate per-tier modulo-m and global modulo-(n-1) mappings.
; Abstract theorem only: no Vec construction, topology discovery, or scheduling.
(set-logic QF_LIA)
(declare-const n Int)
(declare-const r Int)
(declare-const a Int)
(declare-const b Int)
(declare-const t Int)
(declare-const rotation Int)
(declare-const peer Int)
(define-fun valid () Bool
  (and (<= 1 n) (<= n 511)
       (<= 0 r) (< r n)
       (<= 0 a) (< a n) (<= 0 b) (< b n)
       (<= 0 t) (< t n)
       (<= (- 2147483648) rotation) (<= rotation 2147483647)))
; Tier permutation: a bucket of size n, independent normalized rotation r.
(define-fun tier-cycle ((k Int)) Int (mod (+ r k) n))
; Global permutation: compressed peer domain has exactly n-1 members.
(define-fun global-valid () Bool
  (and valid (< a (- n 1)) (< b (- n 1))))
(define-fun global-rank ((k Int)) Int (mod (+ (mod rotation (- n 1)) k) (- n 1)))
(define-fun global-victim ((k Int)) Int
  (ite (< (global-rank k) t) (global-rank k) (+ (global-rank k) 1)))
; Tier range and injectivity.
(push) (assert (and valid (or (< (tier-cycle a) 0) (>= (tier-cycle a) n)))) (check-sat) (pop)
(push) (assert (and valid (distinct a b) (= (tier-cycle a) (tier-cycle b)))) (check-sat) (pop)
; Global range and thief exclusion over the n-1 compressed ranks.
(push) (assert (and global-valid (or (< (global-victim a) 0) (>= (global-victim a) n) (= (global-victim a) t)))) (check-sat) (pop)
(push) (assert (and global-valid (distinct a b) (= (global-victim a) (global-victim b)))) (check-sat) (pop)
; Inverse mapping: every real peer except thief has one compressed rank.
(define-fun compressed () Int (ite (< peer t) peer (- peer 1)))
(define-fun inverse () Int (mod (- compressed (mod rotation (- n 1))) (- n 1)))
(push) (assert (and valid (<= 0 peer) (< peer n) (distinct peer t)
                    (or (< compressed 0) (>= compressed (- n 1))
                        (< inverse 0) (>= inverse (- n 1))
                        (distinct (global-victim inverse) peer)))) (check-sat) (pop)
; Widened i32 rotation plus a rank fits i64 for all admitted peers.
(push) (assert (and valid (or (< (+ rotation a) (- 9223372036854775808))
                              (> (+ rotation a) 9223372036854775807)))) (check-sat) (pop)
; Mutation controls: omit tier wrap; omit global thief skip.
(push) (assert (and valid (>= (+ r a) n))) (check-sat) (pop)
(push) (assert (and global-valid (= (global-rank a) t))) (check-sat) (pop)
; Positive control: maximal peer population, extreme negative rotation.
(push) (assert (and valid (= n 511) (= rotation (- 2147483648))
                    (= a 509) (= t 510))) (check-sat) (pop)
