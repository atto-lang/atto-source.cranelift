; Atomic abstract composition of a finite lease epoch and a logical charge ledger.
; No concrete runtime, concurrent publication, callback, or allocator refinement.
(set-logic ALL)
(declare-const owner Int)
(declare-const actor Int)
(declare-const epoch (_ BitVec 64))
(declare-const presented (_ BitVec 64))
(declare-const other Int)
(declare-const charge Int)
(declare-const limit Int)
(declare-const amount Int)
(declare-const retired Bool)
(declare-const fault Bool)
(declare-const acquiring Bool)
(define-fun MAX () (_ BitVec 64) #xffffffffffffffff)
(define-fun valid ((o Int) (q Int) (e (_ BitVec 64))) Bool
 (and (>= o (- 1)) (>= other 0) (>= q 0) (>= limit 0)
      (<= limit 9223372036854775807) (<= (+ other q) limit)
      (= (= o (- 1)) (= q 0)) (=> (>= o 0) (distinct e #x0000000000000000))))
(define-fun admit-acquire () Bool
 (and (= owner (- 1)) (>= actor 0) (distinct epoch MAX) (> amount 0)
      (<= amount (- limit other))))
(define-fun admit-release () Bool
 (and (>= actor 0) (= owner actor) retired (= presented epoch)))
(define-fun acquire () Bool (and acquiring admit-acquire (not fault)))
(define-fun release () Bool (and (not acquiring) admit-release (not fault)))
(define-fun owner2 () Int (ite acquire actor (ite release (- 1) owner)))
(define-fun charge2 () Int (ite acquire amount (ite release 0 charge)))
(define-fun epoch2 () (_ BitVec 64) (ite acquire (bvadd epoch #x0000000000000001) epoch))
(define-fun changed () Bool (or (distinct owner2 owner) (distinct charge2 charge) (distinct epoch2 epoch)))
(assert (valid owner charge epoch))
; Invariant establishment and preservation.
(push)(assert (not (valid (- 1) 0 #x0000000000000000)))(check-sat)(pop)
(push)(assert (not (valid owner2 charge2 epoch2)))(check-sat)(pop)
; Denial or pre-effect failure cannot consume capacity or an epoch.
(push)(assert fault)(assert changed)(check-sat)(pop)
(push)(assert acquiring)(assert (not admit-acquire))(assert changed)(check-sat)(pop)
(push)(assert (not acquiring))(assert (not admit-release))(assert changed)(check-sat)(pop)
; Exhaustion is terminal for acquisition, not for retirement.
(push)(assert acquiring)(assert (= epoch MAX))(assert changed)(check-sat)(pop)
; Successful acquire advances epoch and accounts exactly for charge.
(push)(assert acquire)(assert (or (not (bvult epoch epoch2)) (distinct charge2 amount) (distinct owner2 actor)))(check-sat)(pop)
; Successful release refunds recorded charge only, preserving other categories and epoch.
(push)(assert release)(assert (or (distinct (+ other charge2) (- (+ other charge) charge)) (distinct epoch2 epoch) (distinct owner2 (- 1))))(check-sat)(pop)
; Independently assert authentication, rather than reusing the admission predicate.
(push)(assert release)(assert (or (< actor 0) (distinct owner actor) (not retired) (distinct presented epoch)))(check-sat)(pop)
; Last valid acquisition and subsequent retirement are each reachable.
(push)(assert acquire)(assert (= epoch2 MAX))(check-sat)(pop)
(push)(assert release)(assert (= epoch MAX))(assert (> charge 0))(check-sat)(pop)
; Mutant witnesses: reserve at exhausted epoch, charge before callback succeeds,
; clear charge for an unauthenticated release, and acquire without reserving.
(push)(assert acquiring)(assert (= epoch MAX))(assert (= owner (- 1)))(assert (> amount 0))(assert (<= amount (- limit other)))(assert (distinct amount charge))(check-sat)(pop)
(push)(assert acquiring)(assert admit-acquire)(assert fault)(assert (distinct amount charge))(check-sat)(pop)
(push)(assert (not acquiring))(assert (>= owner 0))(assert retired)(assert (bvult presented epoch))(assert (not admit-release))(assert (> charge 0))(check-sat)(pop)
(push)(assert acquire)(assert (not (valid actor 0 epoch2)))(check-sat)(pop)
