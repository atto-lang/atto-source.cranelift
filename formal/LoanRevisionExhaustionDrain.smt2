; Abstract finite revision exhaustion and release-only drain protocol.
; A reserved terminal revision closes admission before draining. Revisions
; never wrap within an issuer. Rotation requires empty table and fresh issuer.
; All actions atomic; authenticated release and coherent snapshots assumed.
; No actual runtime, memory ordering, fairness or issuer allocation proof.
(set-logic QF_LIA)
(set-option :timeout 10000)
(declare-const cap Int)
(declare-const capacity Int)
(declare-const rev Int)
(declare-const issuer Int)
(declare-const count Int)
(declare-const closed Bool)
(declare-const op Int) ; 0 grant, 1 release, 2 close, 3 rotate, 4 stutter
(declare-const ticketIssuer Int)
(declare-const authenticated Bool)
(declare-const freshIssuer Int)
(declare-const snapshotIssuer Int)
(declare-const snapshotRev Int)
(declare-const clear Bool)
(assert (and (> cap 0) (> capacity 0) (>= issuer 0)))
(define-fun inv ((r Int) (n Int) (c Bool)) Bool
  (and (<= 0 r cap) (<= 0 n capacity) (= c (= r cap))))
(assert (inv rev count closed))
(define-fun grant () Bool
  (and (= op 0) (not closed) (< (+ rev 1) cap) (< count capacity)))
(define-fun release () Bool
  (and (= op 1) authenticated (= ticketIssuer issuer) (> count 0)))
(define-fun seal () Bool (and (= op 2) (not closed)))
(define-fun rotate () Bool
  (and (= op 3) closed (= count 0) (> freshIssuer issuer)))
(define-fun nr () Int
  (ite rotate 0 (ite seal cap (ite (or grant (and release (not closed))) (+ rev 1) rev))))
(define-fun nc () Int (ite grant (+ count 1) (ite release (- count 1) count)))
(define-fun ni () Int (ite rotate freshIssuer issuer))
(define-fun nd () Bool (= nr cap))
(define-fun admits ((id Int) (r Int) (c Bool)) Bool
  (and clear (= snapshotIssuer id) (= snapshotRev r) (not c)))
; Initialization and inductive preservation.
(push)
(assert (not (inv 0 0 false)))
(check-sat)
(pop)
(push)
(assert (not (inv nr nc nd)))
(check-sat)
(pop)
; Closed state forbids all grants, even with free slots.
(push)
(assert closed) (assert grant)
(check-sat)
(pop)
; At terminal revision a legitimate release remains admitted.
(push)
(assert closed) (assert (= op 1)) (assert authenticated)
(assert (= ticketIssuer issuer)) (assert (> count 0))
(assert (not (and release (= nr cap) (= nc (- count 1)) nd (= ni issuer))))
(check-sat)
(pop)
; Closed drain rank strictly decreases on each authenticated release.
(push)
(assert closed) (assert release)
(assert (not (and (>= nc 0) (< nc count))))
(check-sat)
(pop)
; No issuer reset or revision reset while outstanding loans remain.
(push)
(assert (> count 0)) (assert rotate)
(check-sat)
(pop)
; A retired issuer cannot regain authority after rotation.
(push)
(assert rotate) (assert (= ticketIssuer issuer)) (assert (= ticketIssuer ni))
(check-sat)
(pop)
; Open revision cannot remain unchanged after any admitted table mutation.
(push)
(assert (not closed)) (assert (or grant release))
(assert (<= nr rev))
(check-sat)
(pop)
; A clear snapshot at terminal revision can never authorize new admission:
; require matching issuer, equal revision and open state.
(push)
(assert closed) (assert (admits issuer rev closed))
(check-sat)
(pop)
; A snapshot from before sealing cannot authorize after sealing.
(push)
(assert seal) (assert (admits issuer rev closed)) (assert (admits ni nr nd))
(check-sat)
(pop)
; Old issuer cannot authorize even if revision is reset to its prior value.
(push)
(assert rotate) (assert (= snapshotIssuer issuer)) (assert (admits ni nr nd))
(check-sat)
(pop)
; Witness: last open grant can be refused while a release is still possible.
(push)
(assert (not closed)) (assert (= (+ rev 1) cap)) (assert (> count 0))
(assert (= op 1)) (assert authenticated) (assert (= ticketIssuer issuer))
(assert release) (assert nd)
(check-sat)
(pop)
; Witness: successful final drain followed by fresh rotation is possible.
(push)
(assert closed) (assert (= count 1)) (assert release)
(assert (= nc 0)) (assert (> freshIssuer issuer))
(check-sat)
(pop)
; Mutant: require a revision bump even for release at cap; live loan stranded.
(push)
(assert closed) (assert release) (assert (not (< rev cap)))
(check-sat)
(pop)
; Mutant: rotate with live loans, losing authority to release old tickets.
(push)
(assert closed) (assert (> count 0)) (assert (> freshIssuer issuer))
(assert (= ticketIssuer issuer)) (assert (not (= ticketIssuer freshIssuer)))
(check-sat)
(pop)
; Mutant: reuse issuer and reset revision; an old zero snapshot matches again.
(push)
(assert closed) (assert (= count 0)) (assert (= snapshotIssuer issuer))
(assert (= snapshotRev 0)) (assert (admits issuer 0 false))
(check-sat)
(pop)
; Mutant: use only revision equality and omit closed-state check.
(push)
(assert closed) (assert (> count 0)) (assert clear)
(assert (= snapshotIssuer issuer)) (assert (= snapshotRev rev))
(assert (not (admits issuer rev closed)))
(check-sat)
(pop)
