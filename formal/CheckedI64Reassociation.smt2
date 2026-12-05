; Checked signed i64 addition reassociation: mathematical semantics, not lowering.
(set-logic QF_LIA)
(define-fun lo () Int (- 9223372036854775808))
(define-fun hi () Int 9223372036854775807)
(define-fun fits ((x Int)) Bool (and (<= lo x) (<= x hi)))
(declare-const a Int)
(declare-const b Int)
(declare-const c Int)
(assert (and (fits a) (fits b) (fits c)))
(define-fun left-prefix () Int (+ a b))
(define-fun right-prefix () Int (+ b c))
(define-fun total () Int (+ a b c))
; 0 return, 1 first operation overflow, 2 second operation overflow
(define-fun left-status () Int (ite (not (fits left-prefix)) 1 (ite (not (fits total)) 2 0)))
(define-fun right-status () Int (ite (not (fits right-prefix)) 1 (ite (not (fits total)) 2 0)))
; Both exact mathematical trees yield the same final value.
(push)(assert (distinct (+ (+ a b) c) (+ a (+ b c))))(check-sat)(pop)
; Exact condition for preserving the first failing operation ordinal.
(push)(assert (xor (= left-status right-status) (= (fits left-prefix) (fits right-prefix))))(check-sat)(pop)
; If both prefixes fit, final checked outcomes coincide.
(push)(assert (and (fits left-prefix) (fits right-prefix)))(assert (distinct left-status right-status))(check-sat)(pop)
; Whenever both return, the total is representable.
(push)(assert (= left-status 0))(assert (= right-status 0))(assert (not (fits total)))(check-sat)(pop)
; Reachability: both success, both second-operation overflow.
(push)(assert (= left-status 0))(assert (= right-status 0))(check-sat)(pop)
(push)(assert (= left-status 2))(assert (= right-status 2))(check-sat)(pop)
; Mutant: unchecked reassociation erases a left overflow, or introduces one.
(push)(assert (= left-status 1))(assert (= right-status 0))(check-sat)(pop)
(push)(assert (= left-status 0))(assert (= right-status 1))(check-sat)(pop)
; Mutant: exact final sum alone accepts a trapped expression.
(push)(assert (fits total))(assert (= left-status 1))(check-sat)(pop)
; A shared overflow category is insufficient for first operation identity.
(push)(assert (= left-status 1))(assert (= right-status 2))(check-sat)(pop)
