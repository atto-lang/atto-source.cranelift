; Abstract two-slot coherent-state CAS reference. Finite saturated version,
; fixed sibling charge, authenticated generation inputs. A failed comparison
; retries from fresh state. No hardware representation or weak-memory claim.
(set-logic QF_LIA)
(declare-const cap Int)
(declare-const rest Int)
(declare-const vmax Int)
(declare-const gmax Int)
(declare-const a Int)
(declare-const b Int)
(declare-const ga Int)
(declare-const gb Int)
(declare-const v Int)
(declare-const closed Bool)
(declare-const op1 Int)
(declare-const op2 Int)
(declare-const pick1 Bool)
(declare-const pick2 Bool)
(declare-const tok1 Int)
(declare-const tok2 Int)
(define-fun charge ((p Int)) Int (ite (or (= p 1) (= p 2)) 1 0))
(define-fun busy ((x Int) (y Int)) Int (+ rest (charge x) (charge y)))
(define-fun slot ((p Int) (g Int)) Bool
  (and (<= 0 p 3) (<= 0 g gmax) (=> (= p 0) (< g gmax))
       (=> (or (= p 1) (= p 2)) (> g 0)) (=> (= p 3) (= g gmax))))
(define-fun valid ((x Int) (y Int) (gx Int) (gy Int) (vv Int)) Bool
  (and (slot x gx) (slot y gy) (<= 0 vv vmax) (<= (busy x y) cap)))
(assert (and (> vmax 0) (> gmax 0) (>= rest 0) (>= cap 0) (valid a b ga gb v)))
; 0 allocate, 1 retire, 2 settle, 3 close. Others denied.
(define-fun permit ((x Int) (y Int) (gx Int) (gy Int) (vv Int) (c Bool) (op Int) (pick Bool) (tok Int)) Bool
  (or (and (= op 0) (not c) (< vv vmax) (< (busy x y) cap) (= (ite pick x y) 0))
      (and (= op 1) (= (ite pick x y) 1) (= tok (ite pick gx gy)))
      (and (= op 2) (= (ite pick x y) 2) (= tok (ite pick gx gy)))
      (and (= op 3) (not c))))
(define-fun phase-after ((p Int) (g Int) (op Int) (fire Bool)) Int
  (ite fire (ite (= op 0) 1 (ite (= op 1) 2 (ite (= op 2) (ite (= g gmax) 3 0) p))) p))
(define-fun gen-after ((g Int) (op Int) (fire Bool)) Int (+ g (ite (and fire (= op 0)) 1 0)))
(define-fun ver-after ((vv Int) (fire Bool)) Int (+ vv (ite (and fire (< vv vmax)) 1 0)))
(define-fun close-after ((c Bool) (op Int) (fire Bool)) Bool (or c (and fire (= op 3))))
(define-fun f1 () Bool (permit a b ga gb v closed op1 pick1 tok1))
(define-fun a1 () Int (phase-after a ga op1 (and f1 pick1)))
(define-fun b1 () Int (phase-after b gb op1 (and f1 (not pick1))))
(define-fun ga1 () Int (gen-after ga op1 (and f1 pick1)))
(define-fun gb1 () Int (gen-after gb op1 (and f1 (not pick1))))
(define-fun v1 () Int (ver-after v f1))
(define-fun c1 () Bool (close-after closed op1 f1))
; Client 2 prepared its result against original snapshot, before client 1.
(define-fun old-ok () Bool (permit a b ga gb v closed op2 pick2 tok2))
(define-fun fresh-ok () Bool (permit a1 b1 ga1 gb1 v1 c1 op2 pick2 tok2))
(define-fun old-a () Int (phase-after a ga op2 (and old-ok pick2)))
(define-fun old-b () Int (phase-after b gb op2 (and old-ok (not pick2))))
(define-fun old-ga () Int (gen-after ga op2 (and old-ok pick2)))
(define-fun old-gb () Int (gen-after gb op2 (and old-ok (not pick2))))
(define-fun old-v () Int (ver-after v old-ok))
(define-fun old-c () Bool (close-after closed op2 old-ok))
; Compare complete snapshot even if the version is saturated.
(define-fun same () Bool (and (= v v1) (= a a1) (= b b1) (= ga ga1) (= gb gb1) (= closed c1)))
; Fresh retry computes independent sequential successor from current state.
(define-fun fa () Int (phase-after a1 ga1 op2 (and fresh-ok pick2)))
(define-fun fb () Int (phase-after b1 gb1 op2 (and fresh-ok (not pick2))))
(define-fun fga () Int (gen-after ga1 op2 (and fresh-ok pick2)))
(define-fun fgb () Int (gen-after gb1 op2 (and fresh-ok (not pick2))))
(define-fun fv () Int (ver-after v1 fresh-ok))
(define-fun fc () Bool (close-after c1 op2 fresh-ok))
(define-fun answer () Bool (ite same old-ok fresh-ok))
(define-fun ra () Int (ite same old-a fa))
(define-fun rb () Int (ite same old-b fb))
(define-fun rga () Int (ite same old-ga fga))
(define-fun rgb () Int (ite same old-gb fgb))
(define-fun rv () Int (ite same old-v fv))
(define-fun rc () Bool (ite same old-c fc))
; 1-2: first transition and final composed invariant.
(push) (assert (not (valid a1 b1 ga1 gb1 v1))) (check-sat) (pop)
(push) (assert (not (valid ra rb rga rgb rv))) (check-sat) (pop)
; 3: response and all state fields equal serial execution in commit order.
(push) (assert (or (distinct answer fresh-ok) (distinct ra fa) (distinct rb fb) (distinct rga fga) (distinct rgb fgb) (distinct rv fv) (distinct rc fc))) (check-sat) (pop)
; 4-5: successful first operation always invalidates old full snapshot; denied first stutters.
(push) (assert f1) (assert same) (check-sat) (pop)
(push) (assert (not f1)) (assert (not same)) (check-sat) (pop)
; 6: denied second operation leaves current state unchanged.
(push) (assert (not answer)) (assert (or (distinct ra a1) (distinct rb b1) (distinct rga ga1) (distinct rgb gb1) (distinct rv v1) (distinct rc c1))) (check-sat) (pop)
; 7: closure monotonic, even when version cannot change.
(push) (assert c1) (assert (not rc)) (check-sat) (pop)
; 8: exact charge conservation on second result.
(push) (assert (distinct (busy ra rb) (+ (busy a1 b1) (ite (and answer (= op2 0)) 1 0) (- (ite (and answer (= op2 2)) 1 0))))) (check-sat) (pop)
; 9-10: version and generations do not move backward.
(push) (assert (or (< rv v1) (< rga ga1) (< rgb gb1))) (check-sat) (pop)
(push) (assert (= v1 vmax)) (assert (and answer (= op2 0))) (check-sat) (pop)
; 11-15: nonvacuity: stale duplicate settle, independent cleanup, close race,
; stale denial becomes success, denied first operation permits snapshot use.
(push) (assert (= v vmax)) (assert (= a 2)) (assert pick1) (assert pick2) (assert (= op1 2)) (assert (= op2 2)) (assert f1) (assert old-ok) (assert (not answer)) (check-sat) (pop)
(push) (assert (= v vmax)) (assert (= a 2)) (assert (= b 2)) (assert pick1) (assert (not pick2)) (assert (= op1 2)) (assert (= op2 2)) (assert f1) (assert answer) (assert (= (busy ra rb) rest)) (check-sat) (pop)
(push) (assert (= v vmax)) (assert (= op1 3)) (assert f1) (assert old-ok) (assert (= op2 1)) (assert answer) (assert rc) (check-sat) (pop)
(push) (assert (= v vmax)) (assert (= a 1)) (assert pick1) (assert pick2) (assert (= op1 1)) (assert (= op2 2)) (assert f1) (assert (not old-ok)) (assert answer) (check-sat) (pop)
(push) (assert (not f1)) (assert same) (assert answer) (check-sat) (pop)
