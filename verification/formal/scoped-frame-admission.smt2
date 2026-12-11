; Abstract scoped-call frame admission for Cranelift validate_guest_expr / emit.
; Source snapshot 5766f421ca84edc5c337bcb3a47693f13538c7ab.
; backend.rs blob b7e63c0151f410f47bd710dda1ffcd87a2170586.
; Integer indices, not an extracted proof of compiler or machine code.
(set-logic QF_LIA)
(declare-const args Int)
(declare-const locals Int)
(declare-const init Int)
(declare-const index Int)
(declare-const caller-locals Int)
(declare-const caller-params Int)
(assert (and (>= args 0) (>= locals 0) (>= index 0)
             (>= caller-locals 0) (>= caller-params 0)))
(define-fun legal () Bool (and (<= args 8) (<= (+ args locals) 64)))
(define-fun init-valid () Bool (and (>= init 0) (< init locals)))
(define-fun init-read () Bool (< index (+ args init)))
(define-fun body-read () Bool (< index (+ args locals)))
(define-fun param-read () Bool (< index 0))
; Before initializer i, exactly args+i values have been appended.
(push)(assert legal)(assert init-valid)(assert init-read)
(assert (or (>= index (+ args init)) (>= index 64)))(check-sat)(pop)
; No forward or self-reference admitted.
(push)(assert legal)(assert init-valid)(assert init-read)
(assert (>= index (+ args init)))(check-sat)(pop)
; Append has a slot in capacity, even for a full 64-slot frame.
(push)(assert legal)(assert init-valid)
(assert (or (< (+ args init) 0) (>= (+ args init) 64)))(check-sat)(pop)
; Body sees only frame slots, not caller locals.
(push)(assert legal)(assert body-read)
(assert (>= index (+ args locals)))(check-sat)(pop)
; A callee cannot admit an outer parameter.
(push)(assert legal)(assert param-read)(check-sat)(pop)
; Every admitted initializer reference is also within final frame.
(push)(assert legal)(assert init-valid)(assert init-read)(assert (not body-read))(check-sat)(pop)
; No capacity >64 or arity >8 admitted.
(push)(assert legal)(assert (or (> args 8) (> (+ args locals) 64)))(check-sat)(pop)
; First and last slots can be used at exact capacity.
(push)(assert legal)(assert (= args 8))(assert (= locals 56))(assert (= init 55))
(assert (= index 62))(assert init-read)(check-sat)(pop)
(push)(assert legal)(assert (= args 8))(assert (= locals 56))(assert (= index 63))
(assert body-read)(check-sat)(pop)
; Mutation: <= admits one-past-current initializer slot.
(push)(assert legal)(assert init-valid)(assert (= index (+ args init)))
(assert (<= index (+ args init)))(assert (not init-read))(check-sat)(pop)
; Mutation: final frame size used for initializer admits forward/self slots.
(push)(assert legal)(assert init-valid)(assert body-read)(assert (not init-read))(check-sat)(pop)
; Mutation: retain caller locals instead of frame locals.
(push)(assert legal)(assert (< index caller-locals))(assert (not body-read))(check-sat)(pop)
; Mutation: retain caller params in callee.
(push)(assert legal)(assert (< index caller-params))(assert (not param-read))(check-sat)(pop)
; Mutation: omit arity limit, keep total cap.
(push)(assert (> args 8))(assert (<= (+ args locals) 64))(assert (not legal))(check-sat)(pop)
; Mutation: omit total cap, keep arity limit.
(push)(assert (<= args 8))(assert (> (+ args locals) 64))(assert (not legal))(check-sat)(pop)
