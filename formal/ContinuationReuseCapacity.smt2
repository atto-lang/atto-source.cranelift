; Append to ContinuationGenerationReuse.smt2. A selected slot and an
; arbitrary distinct peer, with remaining slots summarized by charge count.
; Fixed owner per slot, atomic serialized steps; admission closed externally.
; No proof of simultaneous execution, physical authentication or runtime refinement.
(declare-const capacity Int)
(declare-const slots Int)
(declare-const selected Int)
(declare-const peer Int)
(declare-const requestedSlot Int)
(declare-const peerPhase Int)
(declare-const peerGeneration Int)
(declare-const restBusy Int)
(assert (and (>= slots 2) (<= 0 selected) (< selected slots)
  (<= 0 peer) (< peer slots) (distinct selected peer)
  (<= 0 restBusy (- slots 2)) (>= capacity 0)
  (inv peerPhase peerGeneration)))
(define-fun beforeBusy () Int (+ restBusy (charge phase) (charge peerPhase)))
(assert (<= beforeBusy capacity))
(define-fun admitted () Bool
  (and allowed (= requestedSlot selected) (or (not allocate) (< beforeBusy capacity))))
(define-fun resultPhase () Int (ite admitted next-phase phase))
(define-fun resultGeneration () Int (ite admitted next-gen generation))
(define-fun resultPeerPhase () Int peerPhase)
(define-fun resultPeerGeneration () Int peerGeneration)
(define-fun afterBusy () Int (+ restBusy (charge resultPhase) (charge resultPeerPhase)))
; 1-3: inductive local invariant, peer isolation, bounded occupancy.
(push) (assert (not (inv resultPhase resultGeneration))) (check-sat) (pop)
(push) (assert (or (distinct resultPeerPhase peerPhase) (distinct resultPeerGeneration peerGeneration))) (check-sat) (pop)
(push) (assert (or (< afterBusy 0) (> afterBusy capacity) (> afterBusy slots))) (check-sat) (pop)
; 4-6: exact conservation, full admission denial, wrong slot denial.
(push) (assert (distinct afterBusy (+ beforeBusy (ite (and admitted allocate) 1 0) (- (ite (and admitted settle) 1 0))))) (check-sat) (pop)
(push) (assert (= beforeBusy capacity)) (assert allocate) (assert admitted) (check-sat) (pop)
(push) (assert (distinct requestedSlot selected)) (assert admitted) (check-sat) (pop)
; 7-9: same-generation foreign slot denied; stale generation denied; denial stutters.
(push) (assert (= requestedSlot peer)) (assert (= token generation)) (assert (or (= op 1) (= op 2))) (assert admitted) (check-sat) (pop)
(push) (assert (< token generation)) (assert (or (= op 1) (= op 2))) (assert admitted) (check-sat) (pop)
(push) (assert (not admitted)) (assert (or (distinct resultPhase phase) (distinct resultGeneration generation) (distinct afterBusy beforeBusy))) (check-sat) (pop)
; 10-13: retirement retains charge, matching existing work needs no new credit,
; allocation increments generation, and settlement never resets generation.
(push) (assert admitted) (assert retire) (assert (distinct afterBusy beforeBusy)) (check-sat) (pop)
(push) (assert (= requestedSlot selected)) (assert allowed) (assert (not allocate)) (assert (not admitted)) (check-sat) (pop)
(push) (assert admitted) (assert allocate) (assert (distinct resultGeneration (+ generation 1))) (check-sat) (pop)
(push) (assert admitted) (assert settle) (assert (distinct resultGeneration generation)) (check-sat) (pop)
; 14-19: witnesses for cross-slot denial, full denial, settlement at full capacity,
; reuse after settlement, exhaustion with live peer, and closed admission denial.
(push) (assert (= requestedSlot peer)) (assert (= peerGeneration generation)) (assert settle) (assert (not admitted)) (check-sat) (pop)
(push) (assert (= requestedSlot selected)) (assert allocate) (assert (= beforeBusy capacity)) (assert (not admitted)) (check-sat) (pop)
(push) (assert (= requestedSlot selected)) (assert settle) (assert (= beforeBusy capacity)) (assert admitted) (assert (= afterBusy (- capacity 1))) (check-sat) (pop)
(push) (assert (= requestedSlot selected)) (assert allocate) (assert (> generation 0)) (assert (= peerPhase 1)) (assert admitted) (check-sat) (pop)
(push) (assert (= requestedSlot selected)) (assert settle) (assert (= generation limit)) (assert (= peerPhase 1)) (assert admitted) (assert (= resultPhase 3)) (check-sat) (pop)
(push) (assert (= requestedSlot selected)) (assert (= op 0)) (assert (= phase 0)) (assert (not admissionOpen)) (assert (< beforeBusy capacity)) (assert (not admitted)) (check-sat) (pop)
