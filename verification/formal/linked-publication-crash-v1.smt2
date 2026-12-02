; Abstract local filesystem publication outcomes; not a filesystem refinement.
; Phases: 0 before rename, 1 renamed without confirmed directory sync,
; 2 directory sync confirmed. Recovery: 0 absent, 1 old, 2 new, 3 other.
; Assumes old durable image exists, new image file sync before rename,
; and successful directory sync commits the rename.
(set-logic QF_LIA)
(declare-const phase Int)
(declare-const recovered Int)
(declare-const oldEpoch Int)
(declare-const newEpoch Int)
(declare-const currentEpoch Int)
(declare-const authenticated Bool)
(assert (and (<= 0 phase) (<= phase 2)))
(assert (and (<= 0 recovered) (<= recovered 3)))
(assert (and (<= 0 oldEpoch) (<= 0 newEpoch) (<= 0 currentEpoch)))
(define-fun filesystemContract () Bool
  (or (and (= phase 0) (= recovered 1))
      (and (= phase 1) (<= recovered 2))
      (and (= phase 2) (= recovered 2))))
(define-fun admitted () Bool
  (and authenticated
       (or (and (= recovered 1) (= oldEpoch currentEpoch))
           (and (= recovered 2) (= newEpoch currentEpoch)))))
; All positive safety queries use the explicit filesystem assumption.
(push)(assert filesystemContract)(assert (= phase 0))(assert (distinct recovered 1))(check-sat)(pop)
(push)(assert filesystemContract)(assert (= phase 2))(assert (distinct recovered 2))(check-sat)(pop)
(push)(assert admitted)(assert (= recovered 0))(check-sat)(pop)
(push)(assert admitted)(assert (not authenticated))(check-sat)(pop)
(push)(assert admitted)(assert (= recovered 1))(assert (distinct oldEpoch currentEpoch))(check-sat)(pop)
(push)(assert admitted)(assert (= recovered 2))(assert (distinct newEpoch currentEpoch))(check-sat)(pop)
; After rename and before confirmed directory sync all three are possible
; in this conservative model, so an error cannot guarantee rollback.
(push)(assert filesystemContract)(assert (= phase 1))(assert (= recovered 0))(check-sat)(pop)
(push)(assert filesystemContract)(assert (= phase 1))(assert (= recovered 1))(check-sat)(pop)
(push)(assert filesystemContract)(assert (= phase 1))(assert (= recovered 2))(check-sat)(pop)
; A valid image from an obsolete epoch is not admitted.
(push)(assert filesystemContract)(assert (= phase 2))(assert authenticated)(assert (distinct newEpoch currentEpoch))(assert (not admitted))(check-sat)(pop)
; Without the assumed filesystem contract, a successful-sync phase alone
; is not evidence that the recovered image is the new one.
(push)(assert (= phase 2))(assert (= recovered 1))(check-sat)(pop)
