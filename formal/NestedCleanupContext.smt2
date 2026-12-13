; Abstract nested cleanup context stack, atomic sequential transitions.
; Frames indexed by natural depth. Saved parent remaining/active/epoch/payload
; are immutable while nested child runs. A child can be opened only by
; an active cleanup. Restores parent on child completion, never acknowledges
; parent implicitly. No cancellation, liveness, concrete refinement claim.
(set-logic QF_AUFLIA)
(declare-const depth Int)
(declare-const epoch Int)
(declare-const remaining Int)
(declare-const active Bool)
(declare-const payload Int)
(declare-const nextEpoch Int)
(declare-const savedR (Array Int Int))
(declare-const savedE (Array Int Int))
(declare-const savedP (Array Int Int))
(declare-const action Int)
(declare-const childCount Int)
(declare-const childPayload Int)
(declare-const receiptEpoch Int)
(declare-const receiptSlot Int)
; Local invariant plus validity of immediate parent for pop. A separate
; arbitrary-index preservation obligation covers every saved frame.
(define-fun saved-ok ((i Int) (r (Array Int Int)) (e (Array Int Int)) (cur Int)) Bool
  (and (> (select r i) 0) (> (select e i) 0) (< (select e i) cur)))
(define-fun current-ok ((d Int) (e Int) (r Int) (a Bool) (n Int)) Bool
  (and (>= d 0) (> e 0) (<= e n) (>= r 0) (=> a (> r 0))))
(assert (current-ok depth epoch remaining active nextEpoch))
(declare-const k Int)
; 0 begin, 1 acknowledge, 2 descend, 3 ascend, 4 suspend.
(define-fun begin () Bool (and (= action 0) (not active) (> remaining 0)))
(define-fun ack () Bool (and (= action 1) active (= receiptEpoch epoch) (= receiptSlot (- remaining 1))))
(define-fun push-child () Bool (and (= action 2) active (>= childCount 0)))
(define-fun pop-child () Bool (and (= action 3) (> depth 0) (not active) (= remaining 0)
                                   (saved-ok (- depth 1) savedR savedE epoch)))
(define-fun nd () Int (ite push-child (+ depth 1) (ite pop-child (- depth 1) depth)))
(define-fun ne () Int (ite push-child (+ nextEpoch 1) (ite pop-child (select savedE (- depth 1)) epoch)))
(define-fun nr () Int (ite push-child childCount (ite pop-child (select savedR (- depth 1)) (ite ack (- remaining 1) remaining))))
(define-fun na () Bool (or pop-child begin (and active (not ack) (not push-child))))
(define-fun nv () Int (ite push-child childPayload (ite pop-child (select savedP (- depth 1)) payload)))
(define-fun nn () Int (ite push-child (+ nextEpoch 1) nextEpoch))
(define-fun sr () (Array Int Int) (ite push-child (store savedR depth remaining) savedR))
(define-fun se () (Array Int Int) (ite push-child (store savedE depth epoch) savedE))
(define-fun sp () (Array Int Int) (ite push-child (store savedP depth payload) savedP))
; Base and local inductive invariant.
(push)(assert (not (current-ok 0 1 0 false 1)))(check-sat)(pop)
(push)(assert (not (current-ok nd ne nr na nn)))(check-sat)(pop)
; Push preserves every older frame and saves exact parent identity.
(push)(assert push-child)(assert (or (distinct (select sr depth) remaining) (distinct (select se depth) epoch) (distinct (select sp depth) payload) (not (saved-ok depth sr se ne))))(check-sat)(pop)
(push)(assert (and (<= 0 k) (< k depth)))(assert (or (distinct (select sr k) (select savedR k)) (distinct (select se k) (select savedE k)) (distinct (select sp k) (select savedP k))))(check-sat)(pop)
; Pop restores parent and does not implicitly discharge its cleanup.
(push)(assert pop-child)(assert (or (distinct nr (select savedR (- depth 1))) (distinct ne (select savedE (- depth 1))) (distinct nv (select savedP (- depth 1))) (not na) (distinct nn nextEpoch)))(check-sat)(pop)
; Child cannot pop early.
(push)(assert pop-child)(assert (or active (> remaining 0)))(check-sat)(pop)
; Acknowledgment with nonmatching epoch or slot is inert.
(push)(assert (= action 1))(assert (or (distinct receiptEpoch epoch) (distinct receiptSlot (- remaining 1))))(assert (or (distinct nr remaining) (distinct na active) (distinct ne epoch) (distinct nv payload)))(check-sat)(pop)
; Suspension preserves current and saved state.
(push)(assert (= action 4))(assert (or (distinct nd depth) (distinct ne epoch) (distinct nr remaining) (distinct na active) (distinct nv payload) (distinct nn nextEpoch) (distinct sr savedR) (distinct se savedE) (distinct sp savedP)))(check-sat)(pop)
; New child epoch exceeds all previously issued epochs.
(push)(assert push-child)(assert (<= ne nextEpoch))(check-sat)(pop)
; Acknowledgment discharges precisely one current cleanup.
(push)(assert ack)(assert (or (distinct nr (- remaining 1)) na (distinct ne epoch) (distinct nv payload) (distinct sr savedR)))(check-sat)(pop)
; Nonvacuity witnesses: push, pop, stale receipt, nested suspension.
(push)(assert push-child)(assert (> depth 0))(check-sat)(pop)
(push)(assert pop-child)(check-sat)(pop)
(push)(assert (= action 1))(assert active)(assert (< receiptEpoch epoch))(assert (not ack))(check-sat)(pop)
(push)(assert (= action 4))(assert active)(assert (> depth 0))(check-sat)(pop)
; Arbitrary-index inductive preservation of the full live prefix.
; Instantiate the universal pre-invariant only at the indices used by
; this transition. Values outside [0, depth) have no authority.
(declare-const j Int)
(assert (=> (and (<= 0 k) (< k depth)) (saved-ok k savedR savedE epoch)))
(assert (=> (and (> depth 0) (<= 0 k) (< k (- depth 1)))
            (< (select savedE k) (select savedE (- depth 1)))))
(assert (=> (and (<= 0 k) (< k j) (< j depth))
            (< (select savedE k) (select savedE j))))
; Every live saved frame remains valid relative to restored/current epoch.
(push)(assert (and (<= 0 k) (< k nd)))(assert (not (saved-ok k sr se ne)))(check-sat)(pop)
; Strict ordering of all live saved epochs is maintained.
(push)(assert (and (<= 0 k) (< k j) (< j nd)))(assert (>= (select se k) (select se j)))(check-sat)(pop)
; A well-formed finished child has its immediate parent available.
(push)(assert (> depth 0))(assert (saved-ok (- depth 1) savedR savedE epoch))(assert (= action 3))(assert (= remaining 0))(assert (not active))(assert (not pop-child))(check-sat)(pop)
