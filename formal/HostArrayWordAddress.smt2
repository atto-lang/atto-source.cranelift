; Abstract 64-bit word-address obligations for the host-backed Array emitter.
; Caller supplies live exclusive backing; arithmetic cannot prove pointer provenance.
(set-logic QF_BV)
(declare-const ptr (_ BitVec 64))
(declare-const cap (_ BitVec 64))
(declare-const len (_ BitVec 64))
(declare-const idx (_ BitVec 64))
(declare-const j (_ BitVec 64))
(declare-const k (_ BitVec 64))
(define-fun zero () (_ BitVec 64) (_ bv0 64))
(define-fun one () (_ BitVec 64) (_ bv1 64))
(define-fun base () (_ BitVec 64) (bvsub cap one))
(define-fun used () (_ BitVec 64) (bvsub (bvadd cap cap) one))
(assert (or (= cap (_ bv1 64)) (= cap (_ bv2 64)) (= cap (_ bv4 64)) (= cap (_ bv8 64)) (= cap (_ bv16 64))))
(assert (bvule len cap))
(assert (and (distinct ptr zero) (= (bvand ptr (_ bv7 64)) zero) (bvule ptr #xffffffffffffff08)))
(define-fun last () (_ BitVec 64) (bvadd ptr (_ bv247 64)))
(define-fun word ((cell (_ BitVec 64))) (_ BitVec 64) (bvadd ptr (bvmul cell (_ bv8 64))))
(define-fun inside ((cell (_ BitVec 64))) Bool
 (and (bvult cell (_ bv31 64)) (bvule ptr (word cell))
      (bvule (word cell) (bvadd (word cell) (_ bv7 64)))
      (bvule (bvadd (word cell) (_ bv7 64)) last)
      (= (bvand (word cell) (_ bv7 64)) zero)))
(define-fun access-ok () Bool (and (not (bvslt idx zero)) (bvslt idx len)))
(define-fun copy-ok () Bool (and (bvult cap (_ bv16 64)) (bvult j cap)))
(define-fun append-ok () Bool (or (bvult len cap) (and (= len cap) (bvult cap (_ bv16 64)))))
(define-fun append-base () (_ BitVec 64) (ite (= len cap) used base))
(define-fun copy-from () (_ BitVec 64) (bvadd base j))
(define-fun copy-to () (_ BitVec 64) (bvadd used j))
; Every initialization / cleanup store stays in the caller's backing span.
(push)(assert (bvult j (_ bv31 64)))(assert (not (inside j)))(check-sat)(pop)
; Signed access guard bounds the active word, including the last byte.
(push)(assert access-ok)(assert (not (inside (bvadd base idx))))(check-sat)(pop)
; The growth copy reads and writes only complete aligned in-bounds words.
(push)(assert copy-ok)(assert (not (inside copy-from)))(check-sat)(pop)
(push)(assert copy-ok)(assert (not (inside copy-to)))(check-sat)(pop)
; Destination does not alias any byte of the old active region.
(push)(assert copy-ok)(assert (bvult k cap))(assert (not (bvult (bvadd (word (bvadd base k)) (_ bv7 64)) (word copy-to))))(check-sat)(pop)
; Appending after either a growth or a non-growth admission is in bounds.
(push)(assert append-ok)(assert (not (inside (bvadd append-base len))))(check-sat)(pop)
; Maximum length cannot admit another append.
(push)(assert (= len (_ bv16 64)))(assert append-ok)(check-sat)(pop)
; Address-span end must not wrap even at the greatest allowed aligned base.
(push)(assert (bvult last ptr))(check-sat)(pop)
; Nonvacuous controls: last cell, maximum index, largest growth copy, full capacity append.
(push)(assert (= j (_ bv30 64)))(assert (= ptr #xffffffffffffff08))(assert (inside j))(check-sat)(pop)
(push)(assert (= cap (_ bv16 64)))(assert (= len cap))(assert (= idx (_ bv15 64)))(assert access-ok)(check-sat)(pop)
(push)(assert (= cap (_ bv8 64)))(assert (= j (_ bv7 64)))(assert copy-ok)(check-sat)(pop)
(push)(assert (= cap (_ bv8 64)))(assert (= len cap))(assert append-ok)(check-sat)(pop)
