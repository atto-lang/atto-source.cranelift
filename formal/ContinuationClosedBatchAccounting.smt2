; Append after the pinned continuation protocol and closed-batch overlay.
; Ghost counts for a closed, finite batch with no reuse; they are not runtime
; counters. Each allocated slot either remains active, settles, or rolls back.
; Actual scheduler delivery, concurrency, and concrete refinement are not proved.
(define-fun allocated-slot ((s Int)) Int (ite (= s 0) 0 1))
(define-fun active-slot ((s Int)) Int (ite (> (drain-rank s) 0) 1 0))
(define-fun settled-slot ((s Int)) Int (ite (= s 13) 1 0))
(define-fun rolled-back-slot ((s Int)) Int (ite (= s 14) 1 0))
(define-fun published-slot ((s Int)) Int
  (ite (or (<= 5 s 7) (<= 11 s 13)) 1 0))
(define-fun receipt-bit ((r Bool)) Int (ite r 1 0))
(declare-const otherAllocated Int)
(declare-const otherActive Int)
(declare-const otherSettled Int)
(declare-const otherRolledBack Int)
(declare-const otherPublished Int)
(assert (and (<= 0 otherAllocated restSlots) (<= 0 otherActive restRank)
  (<= 0 otherSettled) (<= 0 otherRolledBack) (<= 0 otherPublished otherAllocated)
  (= otherAllocated (+ otherActive otherSettled otherRolledBack))
  (= otherPublished (+ otherSettled restReceipts))))
(define-fun totalAllocated () Int (+ otherAllocated (allocated-slot cs)))
(define-fun totalActive () Int (+ otherActive (active-slot cs)))
(define-fun totalSettled () Int (+ otherSettled (settled-slot cs)))
(define-fun totalRolledBack () Int (+ otherRolledBack (rolled-back-slot cs)))
(define-fun totalPublished () Int (+ otherPublished (published-slot cs)))
(define-fun totalReceipts () Int (+ restReceipts (receipt-bit cr)))
; Closure fixes allocated membership, including denied operations.
(push) (assert (distinct totalAllocated (+ otherAllocated (allocated-slot phase)))) (check-sat) (pop)
; All accepted allocations are partitioned into active and the two outcomes.
(push) (assert (distinct totalAllocated (+ totalActive totalSettled totalRolledBack))) (check-sat) (pop)
; Each publication is either still outstanding or settled, never rolled back.
(push) (assert (distinct totalPublished (+ totalSettled totalReceipts))) (check-sat) (pop)
; Only admitted publication adds to the cumulative publication count.
(push) (assert (distinct totalPublished (+ otherPublished (published-slot phase) (ite (and closed-allowed (= op 4)) 1 0)))) (check-sat) (pop)
; Only admitted settlement advances the settled count.
(push) (assert (distinct totalSettled (+ otherSettled (settled-slot phase) (ite (and closed-allowed (= op 9)) 1 0)))) (check-sat) (pop)
; Only admitted rollback retirement advances the rolled-back count.
(push) (assert (distinct totalRolledBack (+ otherRolledBack (rolled-back-slot phase) (ite (and closed-allowed (= op 13)) 1 0)))) (check-sat) (pop)
; Rank zero accounts for every allocation and every publication.
(push) (assert (= after-rank 0)) (assert (or (distinct totalAllocated (+ totalSettled totalRolledBack)) (distinct totalPublished totalSettled))) (check-sat) (pop)
; Cumulative publications cannot exceed admitted membership.
(push) (assert (> totalPublished totalAllocated)) (check-sat) (pop)
; Nonvacuity: publication, settlement and rollback can each occur.
(push) (assert (and closed-allowed (= op 4))) (check-sat) (pop)
(push) (assert (and closed-allowed (= op 9))) (check-sat) (pop)
(push) (assert (and closed-allowed (= op 13))) (check-sat) (pop)
