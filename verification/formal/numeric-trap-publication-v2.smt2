; Candidate contract for scalar/tagged Result output publication.
; Abstract model only: no Rust, CLIF, native ABI or concurrency refinement.
; Error IDs are provisional. All non-ordinary errors must bypass trap.
; Replay: z3 -smt2 numeric-trap-publication-v2.smt2
; Expected: unsat unsat unsat unsat unsat unsat unsat unsat sat sat sat sat sat sat sat sat
(set-logic QF_BV)
(declare-const status (_ BitVec 8))
(declare-const tagged Bool)
(declare-const entry-tagged Bool)
(declare-const base (_ BitVec 64))
(declare-const capacity (_ BitVec 64))
(declare-const value (_ BitVec 64))
(declare-const before0 (_ BitVec 64))
(declare-const before1 (_ BitVec 64))
(declare-const before2 (_ BitVec 64))
(declare-const offset (_ BitVec 64))
; Status 0: success; 1/2: ordinary arithmetic errors; others escape.
(define-fun ordinary () Bool (or (= status #x01) (= status #x02)))
(define-fun size () (_ BitVec 64) (ite entry-tagged #x0000000000000018 #x0000000000000008))
(define-fun extent65 () (_ BitVec 65) (bvadd ((_ zero_extend 1) base) ((_ zero_extend 1) capacity)))
(define-fun address-ok () Bool (and (distinct base #x0000000000000000)
  (= (bvand base #x0000000000000007) #x0000000000000000)
  (bvule extent65 (concat #b1 #x0000000000000000))))
(define-fun admitted () Bool (and (= tagged entry-tagged) (bvuge capacity size) address-ok))
(define-fun publish () Bool (and admitted (or (= status #x00) (and tagged ordinary))))
(define-fun tag-value () (_ BitVec 64) (ite (= status #x00) #x0000000000000000 #x0000000000000001))
(define-fun payload () (_ BitVec 64) (ite (= status #x00) value #x0000000000000000))
(define-fun error-id () (_ BitVec 64) (ite (= status #x00) #x0000000000000000
  (ite (= status #x01) #x0000000000010001 #x0000000000010002)))
(define-fun after0 () (_ BitVec 64) (ite publish (ite tagged tag-value value) before0))
(define-fun after1 () (_ BitVec 64) (ite (and publish tagged) payload before1))
(define-fun after2 () (_ BitVec 64) (ite (and publish tagged) error-id before2))
(define-fun slot () Bool (or (= offset #x0000000000000000)
  (and tagged (or (= offset #x0000000000000008) (= offset #x0000000000000010)))))
(define-fun end65 () (_ BitVec 65) (bvadd (bvadd ((_ zero_extend 1) base) ((_ zero_extend 1) offset))
  (_ bv8 65)))
; Separate decoder checks the final record rather than assuming a valid tag.
(define-fun decoder-ok () Bool (or
 (and (= after0 #x0000000000000000) (= after2 #x0000000000000000))
 (and (= after0 #x0000000000000001) (= after1 #x0000000000000000)
      (or (= after2 #x0000000000010001) (= after2 #x0000000000010002)))))
; 1. No publication when caller and entry ABI disagree.
(push) (assert (and (distinct tagged entry-tagged) publish)) (check-sat) (pop)
; 2. No admitted slot crosses the physical address-space or object bound.
(push) (assert (and publish slot (or (bvugt end65 extent65)
  (bvugt end65 (concat #b1 #x0000000000000000))))) (check-sat) (pop)
; 3. Denied/escaping calls preserve every output word.
(push) (assert (and (not publish) (or (distinct after0 before0) (distinct after1 before1)
  (distinct after2 before2)))) (check-sat) (pop)
; 4. Scalar success never touches adjacent slots (canaries).
(push) (assert (and publish (not tagged) (or (distinct after1 before1)
  (distinct after2 before2)))) (check-sat) (pop)
; 5. Non-ordinary status cannot be converted to Result success.
(push) (assert (and publish (distinct status #x00) (not ordinary))) (check-sat) (pop)
; 6. All published tagged records satisfy the independent decoder.
(push) (assert (and publish tagged (not decoder-ok))) (check-sat) (pop)
; 7. Published success preserves the complete signed-64 bit pattern.
(push) (assert (and publish tagged (= status #x00) (distinct after1 value))) (check-sat) (pop)
; 8. Distinct ordinary errors retain distinct candidate identities.
(push) (assert (and publish tagged ordinary (or
  (and (= status #x01) (distinct after2 #x0000000000010001))
  (and (= status #x02) (distinct after2 #x0000000000010002))))) (check-sat) (pop)
; Nonvacuity: scalar success, tagged success and each ordinary failure.
(push) (assert (and publish (not tagged) (= status #x00))) (check-sat) (pop)
(push) (assert (and publish tagged (= status #x00))) (check-sat) (pop)
(push) (assert (and publish tagged (= status #x01))) (check-sat) (pop)
(push) (assert (and publish tagged (= status #x02))) (check-sat) (pop)
; An escaping failure is reachable even with otherwise valid tagged admission.
(push) (assert (and admitted tagged (= status #x03) (not publish))) (check-sat) (pop)
; Mutation witnesses: dropping extent, dropping ABI kind, treating all failures as ordinary.
(push) (assert (and tagged entry-tagged (bvuge capacity size)
  (= base #xfffffffffffffff8) (= capacity #x0000000000000018)
  (= offset #x0000000000000010) (not address-ok)
  (bvugt end65 (concat #b1 #x0000000000000000)))) (check-sat) (pop)
(push) (assert (and (not tagged) entry-tagged (bvuge capacity size) address-ok
  (not admitted))) (check-sat) (pop)
(push) (assert (and admitted tagged (= status #x03) (not ordinary) (not publish))) (check-sat) (pop)
