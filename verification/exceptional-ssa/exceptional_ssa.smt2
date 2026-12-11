(set-logic QF_BV)
; Bounded abstract protected region: three potentially fallible SSA definitions.
; Independent symbolic fault inputs and arbitrary result words.
(declare-const f0 Bool)
(declare-const f1 Bool)
(declare-const f2 Bool)
(declare-const v0 (_ BitVec 64))
(declare-const v1 (_ BitVec 64))
(declare-const v2 (_ BitVec 64))
(declare-const fallback (_ BitVec 64))
; The transition system stops after the first fault; mask records initialized SSA slots.
(define-fun step ((m (_ BitVec 3)) (running Bool) (fault Bool) (bit (_ BitVec 3))) (_ BitVec 3)
  (ite (and running (not fault)) (bvor m bit) m))
(define-fun m0 () (_ BitVec 3) (step #b000 true f0 #b001))
(define-fun m1 () (_ BitVec 3) (step m0 (= m0 #b001) f1 #b010))
(define-fun m2 () (_ BitVec 3) (step m1 (= m1 #b011) f2 #b100))
(define-fun normal () Bool (= m2 #b111))
(define-fun published () (_ BitVec 64) (ite normal v2 fallback))
; Independent first-failure oracle, written as a priority decision tree.
(define-fun oracle-mask () (_ BitVec 3) (ite f0 #b000 (ite f1 #b001 (ite f2 #b011 #b111))))
(define-fun oracle-value () (_ BitVec 64) (ite f0 fallback (ite f1 fallback (ite f2 fallback v2))))
; 1. Exact initialized prefix.
(push)
(assert (not (= m2 oracle-mask)))
(check-sat)
(pop)
; 2. Normal edge requires all definitions initialized.
(push)
(assert (and normal (or f0 f1 f2)))
(check-sat)
(pop)
; 3. Failure cannot initialize the failed or subsequent slots.
(push)
(assert (or (and f0 (not (= m2 #b000)))
            (and (not f0) f1 (not (= m2 #b001)))
            (and (not f0) (not f1) f2 (not (= m2 #b011)))))
(check-sat)
(pop)
; 4. Join publication agrees with independent priority oracle for every value.
(push)
(assert (not (= published oracle-value)))
(check-sat)
(pop)
; 5. Handler never publishes a protected result in place of the fallback.
(push)
(assert (and (not normal) (not (= published fallback))))
(check-sat)
(pop)
; 6. Normal edge cannot take the handler value instead of the last result.
(push)
(assert (and normal (not (= published v2))))
(check-sat)
(pop)
; Control 1: treating a failed definition as initialized is detectably wrong.
(push)
(assert (and f0 (not (= (bvor m2 #b001) oracle-mask))))
(check-sat)
(pop)
; Control 2: executing the last step unconditionally can initialize after failure.
(push)
(assert (and f0 (not f2) (not (= (step m1 true f2 #b100) oracle-mask))))
(check-sat)
(pop)
; Control 3: an unconditional normal-result publication violates fallback semantics.
(push)
(assert (and (not normal) (not (= v2 oracle-value))))
(check-sat)
(pop)
; Control 4: using an earlier protected SSA result as the normal join value is wrong.
(push)
(assert (and normal (not (= v0 oracle-value))))
(check-sat)
(pop)
