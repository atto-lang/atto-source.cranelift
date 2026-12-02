; Abstract size accounting for linked generation envelope, not Rust refinement.
(set-logic QF_LIA)
(declare-const prior Int)
(declare-const key Int)
(declare-const object Int)
(declare-const entries Int)
(assert (and (<= 34 prior) (<= prior 4194304)))
(assert (and (<= 1 key) (<= key 262144)))
(assert (and (<= 1 object) (<= object 1048576)))
(assert (and (<= 0 entries) (<= entries 16)))
(define-fun next () Int (+ prior 8 key object))
(define-fun admitted () Bool (<= next 4194304))
; The actual admitted addition cannot exceed either u32 or usize64.
(push)(assert (> next 4294967295))(check-sat)(pop)
; No admitted record crosses the maximum envelope size.
(push)(assert admitted)(assert (> next 4194304))(check-sat)(pop)
; All count fields fit the serialized u32 domain.
(push)(assert (or (> key 4294967295) (> object 4294967295) (> entries 4294967295)))(check-sat)(pop)
; Entry growth is strictly positive and includes both length headers.
(push)(assert (< (- next prior) 10))(check-sat)(pop)
; Exact boundary and one-byte overflow are reachable.
(push)(assert (= key 1))(assert (= object 1))(assert (= next 4194304))(assert admitted)(check-sat)(pop)
(push)(assert (= key 1))(assert (= object 1))(assert (= next 4194305))(assert (not admitted))(check-sat)(pop)
; Omitting the two length headers would admit an oversized record.
(push)(assert (<= (+ prior key object) 4194304))(assert (not admitted))(check-sat)(pop)
