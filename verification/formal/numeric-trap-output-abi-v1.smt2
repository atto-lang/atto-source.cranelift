; Abstract ABI admission model, not a proof of Rust/CLIF machine code.
; Scalar ABI has one 8-byte slot; numeric Result has three 8-byte slots.
; Use the last-byte bound to avoid wrapping offset+width arithmetic.
; Replay: z3 -smt2 numeric-trap-output-abi-v1.smt2
; Expected: unsat unsat unsat sat sat sat unsat unsat sat sat
(set-logic QF_BV)
(declare-const capacity (_ BitVec 64))
(declare-const offset (_ BitVec 64))
(declare-const tagged Bool)
(declare-const result-entry Bool)
(define-fun width () (_ BitVec 64) #x0000000000000008)
(define-fun admitted () Bool
  (and (= tagged result-entry)
       (bvuge capacity (ite result-entry #x0000000000000018 width))))
(define-fun write-slot () Bool
  (or (= offset #x0000000000000000)
      (and result-entry (or (= offset #x0000000000000008)
                            (= offset #x0000000000000010)))))
(define-fun fits () Bool
  (and (bvuge capacity width) (bvule offset (bvsub capacity width))))
; Every admitted write fits in the advertised capacity.
(push) (assert (and admitted write-slot (not fits))) (check-sat) (pop)
; A tagged entry is never admitted with a scalar-only 8-byte output.
(push) (assert (and admitted result-entry (= capacity width))) (check-sat) (pop)
; Scalar caller cannot enter tagged result ABI even with a larger buffer.
(push) (assert (and admitted (not tagged) result-entry)) (check-sat) (pop)
; Mutant: checking only a single-slot capacity permits an out-of-bounds store.
(push) (assert (and result-entry tagged (= capacity width) write-slot (not fits))) (check-sat) (pop)
; Nonvacuity: scalar write at offset zero is admitted.
(push) (assert (and admitted (not tagged) (= capacity width) write-slot fits)) (check-sat) (pop)
; Nonvacuity: final tagged output store is admitted at minimum capacity.
(push) (assert (and admitted tagged (= capacity #x0000000000000018)
                    (= offset #x0000000000000010) write-slot fits)) (check-sat) (pop)
; Tagged output shape: success has zero error, failure has zero payload.
(declare-const status (_ BitVec 2))
(declare-const value (_ BitVec 64))
(assert (bvule status #b10))
(define-fun tag () (_ BitVec 64) (ite (= status #b00) #x0000000000000000 #x0000000000000001))
(define-fun payload () (_ BitVec 64) (ite (= status #b00) value #x0000000000000000))
(define-fun error-id () (_ BitVec 64)
  (ite (= status #b00) #x0000000000000000
       (ite (= status #b01) #x0000000000010001 #x0000000000010002)))
(push) (assert (and (= status #b00) (or (distinct tag #x0000000000000000)
   (distinct payload value) (distinct error-id #x0000000000000000)))) (check-sat) (pop)
(push) (assert (and (distinct status #b00) (or (distinct tag #x0000000000000001)
   (distinct payload #x0000000000000000)
   (distinct error-id (ite (= status #b01) #x0000000000010001 #x0000000000010002))))) (check-sat) (pop)
; Mutant: preserving stale nonzero payload on failure has a witness.
(push) (assert (and (distinct status #b00) (distinct value payload))) (check-sat) (pop)
; Mutant: wrapping offset+width test can accept a write near UINT64_MAX.
(push) (assert (and (bvule (bvadd offset width) capacity) (not fits)
                    (= capacity #x0000000000000018))) (check-sat) (pop)
