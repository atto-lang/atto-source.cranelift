; Abstract owner scope cancellation / borrow / append composition.
; An admitted append has an explicit pending token. Cancellation is signal-only.
; Atomic abstract events; not a Rust memory model or production-code refinement.
(set-logic QF_LIA)
(declare-const cancelled Bool)
(declare-const closed Bool)
(declare-const readers Int)
(declare-const writer Bool)
(declare-const pending Bool)
(declare-const len Int)
(declare-const cap Int)
(declare-const gen Int)
(declare-const action Int)
(declare-const fault Bool)
(define-fun maxgen () Int 18446744073709551615)
(define-fun valid ((c Bool) (r Int) (w Bool) (p Bool) (l Int) (g Int)) Bool
 (and (<= 0 r) (<= r 2) (=> w (= r 0)) (=> p (and (= r 0) (not w)))
      (=> c (and (= r 0) (not w) (not p)))
      (<= 0 l) (<= l cap) (<= 1 g) (<= g maxgen)))
(assert (and (<= 1 cap) (<= cap 8388608) (valid closed readers writer pending len gen)))
(define-fun idle () Bool (and (= readers 0) (not writer) (not pending)))
(define-fun open () Bool (and (not closed) (not cancelled)))
; Events: acquire reader, acquire writer, begin append, signal cancellation,
; release reader, release writer, complete append, finish scope.
(define-fun ar () Bool (and (= action 0) open (not writer) (not pending) (< readers 2)))
(define-fun aw () Bool (and (= action 1) open idle))
(define-fun ap () Bool (and (= action 2) open idle (< len cap) (< gen maxgen)))
(define-fun cancel () Bool (= action 3))
(define-fun rr () Bool (and (= action 4) (> readers 0)))
(define-fun rw () Bool (and (= action 5) writer))
(define-fun settle () Bool (and (= action 6) pending))
(define-fun commit () Bool (and settle (not fault)))
(define-fun finish () Bool (and (= action 7) (not closed) idle))
(define-fun nc () Bool (or cancelled cancel))
(define-fun nx () Bool (or closed finish))
(define-fun nr () Int (ite ar (+ readers 1) (ite rr (- readers 1) readers)))
(define-fun nw () Bool (ite aw true (ite rw false writer)))
(define-fun np () Bool (ite ap true (ite settle false pending)))
(define-fun nl () Int (ite commit (+ len 1) len))
(define-fun ng () Int (ite commit (+ gen 1) gen))
; 1: inductive preservation, including bounded row and generation counters.
(push)(assert (=> pending (and (< len cap) (< gen maxgen))))(assert (not (valid nx nr nw np nl ng)))(check-sat)(pop)
; 2: pending admission retains its capacity and generation reservation.
(push)(assert (=> pending (and (< len cap) (< gen maxgen))))(assert np)(assert (or (>= nl cap) (>= ng maxgen)))(check-sat)(pop)
; 3: cancellation monotonic, even if finish or completion follows it.
(push)(assert cancelled)(assert (not nc))(check-sat)(pop)
; 4: cancelled or closed scope cannot admit new authority.
(push)(assert (or cancelled closed))(assert (or ar aw ap))(check-sat)(pop)
; 5: cancellation never invalidates an existing borrow or pending append.
(push)(assert (= action 3))(assert (or (distinct nr readers) (distinct nw writer) (distinct np pending) (distinct nl len) (distinct ng gen) (distinct nx closed)))(check-sat)(pop)
; 6: no finish while a borrow or append remains outstanding.
(push)(assert (or (> readers 0) writer pending))(assert finish)(check-sat)(pop)
; 7: failed append leaves counters unchanged, consumes pending token.
(push)(assert (= action 6))(assert pending)(assert fault)(assert (or np (distinct nl len) (distinct ng gen)))(check-sat)(pop)
; 8: successful append requires a previously admitted token and no fault.
(push)(assert commit)(assert (or (not pending) fault (distinct action 6)))(check-sat)(pop)
; 9: successful append advances both counters exactly once.
(push)(assert commit)(assert (or np (distinct nl (+ len 1)) (distinct ng (+ gen 1))))(check-sat)(pop)
; 10: no other event changes counters (independent predicate).
(push)(assert (or (distinct action 6) (not pending) fault))(assert (or (distinct nl len) (distinct ng gen)))(check-sat)(pop)
; 11: no repeat finish or new authority after close.
(push)(assert closed)(assert (or finish ar aw ap (not nx)))(check-sat)(pop)
; 12: denied append initiation preserves pending and both counters.
(push)(assert (= action 2))(assert (or closed cancelled (not idle) (>= len cap) (>= gen maxgen)))(assert (or (distinct np pending) (distinct nl len) (distinct ng gen)))(check-sat)(pop)
; 13-16: reachable shapes: admitted append can settle after cancellation;
; cancelled reader can release; cancelled drained scope can finish; fault settles.
(push)(assert cancelled)(assert pending)(assert (< len cap))(assert (< gen maxgen))(assert commit)(check-sat)(pop)
(push)(assert cancelled)(assert (> readers 0))(assert rr)(check-sat)(pop)
(push)(assert cancelled)(assert finish)(check-sat)(pop)
(push)(assert pending)(assert fault)(assert settle)(assert (not np))(check-sat)(pop)
