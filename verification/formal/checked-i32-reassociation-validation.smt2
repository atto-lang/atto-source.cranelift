; Checked addition reassociation, including intermediate overflow disposition.
(set-logic QF_BV)
(declare-const a (_ BitVec 32))
(declare-const b (_ BitVec 32))
(declare-const c (_ BitVec 32))
(define-fun w ((x (_ BitVec 32))) (_ BitVec 34) ((_ sign_extend 2) x))
(define-fun fits ((x (_ BitVec 34))) Bool (= x (w ((_ extract 31 0) x))))
(define-fun ab () (_ BitVec 34) (bvadd (w a) (w b)))
(define-fun bc () (_ BitVec 34) (bvadd (w b) (w c)))
(define-fun total () (_ BitVec 34) (bvadd ab (w c)))
(define-fun left-ok () Bool (and (fits ab) (fits total)))
(define-fun right-ok () Bool (and (fits bc) (fits total)))
(define-fun left-result () (_ BitVec 32) (bvadd (bvadd a b) c))
(define-fun right-result () (_ BitVec 32) (bvadd a (bvadd b c)))
; When both checked trees succeed, result equality follows.
(push)(assert left-ok)(assert right-ok)(assert (distinct left-result right-result))(check-sat)(pop)
; If intermediate representability is equivalent, success disposition is equivalent.
(push)(assert (= (fits ab) (fits bc)))(assert (distinct left-ok right-ok))(check-sat)(pop)
; Final result alone does not justify reassociation: both asymmetries are reachable.
(push)(assert (fits total))(assert left-ok)(assert (not right-ok))(check-sat)(pop)
(push)(assert (fits total))(assert right-ok)(assert (not left-ok))(check-sat)(pop)
