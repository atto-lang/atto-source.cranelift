; Logical reservation identity and retry protocol, two distinct handles.
; Atomic transitions under a shared slice lock. Callback failures are pre-effect.
; Bulk retirement is abstracted as an atomic successful refund or inert failure.
; No physical reclamation, liveness, or concurrent implementation refinement claim.
(set-logic QF_LIA)
(declare-const live0 Bool)
(declare-const live1 Bool)
(declare-const closed Bool)
(declare-const bytes0 Int)
(declare-const bytes1 Int)
(declare-const charge Int)
(declare-const refunded Int)
(declare-const action Int) ; 0 handle0, 1 handle1, 2 bulk close
(declare-const fault Bool)
(define-fun valid ((a Bool) (b Bool) (c Bool) (q Int) (r Int)) Bool
  (and (>= q 0) (>= r 0) (= (+ q r) (+ bytes0 bytes1))
       (= q (ite c 0 (+ (ite a bytes0 0) (ite b bytes1 0))))))
(assert (and (>= bytes0 0) (>= bytes1 0)))
(assert (valid live0 live1 closed charge refunded))
(define-fun one0 () Bool (and (= action 0) live0 (not closed) (not fault)))
(define-fun one1 () Bool (and (= action 1) live1 (not closed) (not fault)))
(define-fun bulk () Bool (and (= action 2) (not closed) (not fault)))
(define-fun amount () Int (ite bulk charge (+ (ite one0 bytes0 0) (ite one1 bytes1 0))))
(define-fun na () Bool (and live0 (not one0)))
(define-fun nb () Bool (and live1 (not one1)))
(define-fun nc () Bool (or closed bulk))
(define-fun nq () Int (- charge amount))
(define-fun nr () Int (+ refunded amount))
; 1 initial state, 2 induction.
(push)(assert (not (valid true true false (+ bytes0 bytes1) 0)))(check-sat)(pop)
(push)(assert (not (valid na nb nc nq nr)))(check-sat)(pop)
; 3 pre-effect failure preserves the retry authority and all balances.
(push)(assert fault)(assert (or (distinct na live0) (distinct nb live1) (distinct nc closed) (distinct nq charge) (distinct nr refunded)))(check-sat)(pop)
; 4 duplicate close cannot consume a sibling's charge.
(push)(assert (= action 0))(assert (not live0))(assert (or (distinct nq charge) (distinct nr refunded) (distinct nb live1)))(check-sat)(pop)
; 5 individual close does not mutate the other handle.
(push)(assert (= action 0))(assert (distinct nb live1))(check-sat)(pop)
; 6 bulk close returns all remaining logical charge.
(push)(assert bulk)(assert (or (not nc) (distinct nq 0) (distinct nr (+ bytes0 bytes1))))(check-sat)(pop)
; 7 already bulk-closed cannot refund again.
(push)(assert closed)(assert (or (distinct nq charge) (distinct nr refunded)))(check-sat)(pop)
; 8 successful individual close consumes exactly its own charge.
(push)(assert one0)(assert (or na (distinct nq (- charge bytes0)) (distinct nr (+ refunded bytes0))))(check-sat)(pop)
; 9-12 nonvacuity: failed individual, successful individual, duplicate, bulk.
(push)(assert (not closed))(assert live0)(assert fault)(assert (= action 0))(assert (> bytes0 0))(check-sat)(pop)
(push)(assert one0)(assert (> bytes0 0))(check-sat)(pop)
(push)(assert (not live0))(assert live1)(assert (not closed))(assert (= action 0))(assert (> bytes1 0))(check-sat)(pop)
(push)(assert bulk)(assert (> charge 0))(check-sat)(pop)
