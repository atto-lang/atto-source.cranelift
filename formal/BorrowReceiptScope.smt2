; MODEL_ONLY: abstract postconditions for a single case. Snapshots do not
; certify a compiler, executed artifact, transient mutation or filesystem isolation.
(set-logic QF_BV)
(declare-const synthetic Bool)
(declare-const negative Bool)
(declare-const semantic-reject Bool)
(declare-const compile-ok Bool)
(declare-const execute-ok Bool)
(declare-const adapter-pre Bool)
(declare-const adapter-post-compile Bool)
(declare-const adapter-pre-execute Bool)
(declare-const adapter-post-execute Bool)
(declare-const source-post-compile Bool)
(declare-const source-post-execute Bool)
(declare-const rejection-dir-clean Bool)
(define-fun compile-intact () Bool (and adapter-pre adapter-post-compile source-post-compile))
(define-fun execution-intact () Bool (and adapter-pre-execute adapter-post-execute source-post-execute))
(define-fun pass () Bool
 (and compile-intact (ite negative (and semantic-reject rejection-dir-clean)
 (and compile-ok execute-ok execution-intact))))
; 0 no receipt, 1 synthetic, 2 adapter contract, 3 compiler qualification (unreachable).
(define-fun scope () (_ BitVec 2) (ite pass (ite synthetic #b01 #b10) #b00))
; Arbitrary prior aggregate, with 3 forbidden. A failed case cannot produce a passing aggregate.
(declare-const prior-all-pass Bool)
(define-fun aggregate () (_ BitVec 2) (ite prior-all-pass scope #b00))
; 7 safety checks.
(push)(assert (= aggregate #b11))(check-sat)(pop)
(push)(assert synthetic)(assert (= aggregate #b10))(check-sat)(pop)
(push)(assert (not synthetic))(assert (= aggregate #b01))(check-sat)(pop)
(push)(assert (not prior-all-pass))(assert (distinct aggregate #b00))(check-sat)(pop)
(push)(assert pass)(assert (not compile-intact))(check-sat)(pop)
(push)(assert pass)(assert negative)(assert (or (not semantic-reject) (not rejection-dir-clean)))(check-sat)(pop)
(push)(assert pass)(assert (not negative))(assert (not (and compile-ok execute-ok execution-intact)))(check-sat)(pop)
; Defect witnesses for omitted positive source check, adapter mutation guard,
; dirty rejection acceptance, or failed earlier case ignored.
(push)(assert (and (not negative) compile-intact compile-ok execute-ok adapter-pre-execute adapter-post-execute (not source-post-execute) (not pass)))(check-sat)(pop)
(push)(assert (and (not negative) adapter-pre (not adapter-post-compile) source-post-compile compile-ok execute-ok execution-intact (not pass)))(check-sat)(pop)
(push)(assert (and negative compile-intact semantic-reject (not rejection-dir-clean) (not pass)))(check-sat)(pop)
(push)(assert pass)(assert (not prior-all-pass))(assert (distinct scope aggregate))(check-sat)(pop)
; Nonvacuous positive controls for both accepted receipt scopes.
(push)(assert synthetic)(assert negative)(assert (= aggregate #b01))(check-sat)(pop)
(push)(assert (not synthetic))(assert (not negative))(assert (= aggregate #b10))(check-sat)(pop)

; MODEL_ONLY: completeness of an ordered inventory prefix, length 3 or 6.
; The trusted enumerator supplies current case index, count and aggregate.
(declare-const n (_ BitVec 4))
(declare-const done (_ BitVec 4))
(declare-const idx (_ BitVec 4))
(declare-const good Bool)
(declare-const step-good Bool)
(assert (or (= n #x3) (= n #x6)))
(assert (bvule done n))
(define-fun admitted () Bool (and (bvult done n) (= idx done)))
(define-fun next-done () (_ BitVec 4) (ite admitted (bvadd done #x1) done))
(define-fun next-good () Bool (and good admitted step-good))
(define-fun final-pass () Bool (and (= next-done n) next-good))
(push)(assert (bvugt next-done n))(check-sat)(pop)
(push)(assert final-pass)(assert (not admitted))(check-sat)(pop)
(push)(assert final-pass)(assert (not good))(check-sat)(pop)
(push)(assert final-pass)(assert (not step-good))(check-sat)(pop)
(push)(assert final-pass)(assert (distinct next-done n))(check-sat)(pop)
; Repeated/out-of-order step cannot be a passing receipt, even with a good subprocess.
(push)(assert (and good step-good (bvult done n) (distinct idx done) (not final-pass)))(check-sat)(pop)
; Nonvacuous final valid step; sticky-failure mutant has a witness at final index.
(push)(assert final-pass)(check-sat)(pop)
(push)(assert (and admitted (= next-done n) (not good) step-good (not final-pass)))(check-sat)(pop)
