; Finite issuer allocation, arbitrary observed identity, no reuse.
; Single atomic monotonic allocator; identity 0 reserved invalid.
; Retirement does not rewind frontier and remains possible at exhaustion.
; Assumes truthful empty-table and authenticated retirement, no restart reset,
; and globally shared allocator namespace. No implementation or memory proof.
(set-logic QF_AUFLIA)
(set-option :timeout 10000)
(declare-const cap Int)
(declare-const frontier Int)
(declare-const active (Array Int Bool))
(declare-const i Int)
(declare-const target Int)
(declare-const ticket Int)
(declare-const op Int) ; 0 allocate, 1 retire, other stutter
(declare-const empty Bool)
(declare-const auth Bool)
(assert (and (> cap 0) (<= 0 frontier cap)))
(define-fun inv ((f Int) (a (Array Int Bool)) (j Int)) Bool
  (=> (select a j) (<= 1 j f)))
(define-fun alloc () Bool (and (= op 0) (< frontier cap)))
(define-fun retire () Bool
  (and (= op 1) auth empty (<= 1 target frontier) (select active target)))
(define-fun nf () Int (ite alloc (+ frontier 1) frontier))
(define-fun na () (Array Int Bool)
  (ite alloc (store active (+ frontier 1) true)
    (ite retire (store active target false) active)))
; Empty initial allocator has no active identities.
(push)
(assert (= frontier 0)) (assert (not (select active i)))
(assert (not (inv frontier active i)))
(check-sat)
(pop)
(assert (inv frontier active i))
; Arbitrary-index safety is inductive.
(push)
(assert (not (inv nf na i)))
(check-sat)
(pop)
; Frontier is bounded and never decreases.
(push)
(assert (not (<= frontier nf cap)))
(check-sat)
(pop)
; Newly issued identity is strictly fresh relative to all historical IDs.
(push)
(assert alloc) (assert (<= 1 ticket frontier))
(assert (= ticket nf))
(check-sat)
(pop)
; Allocation cannot overwrite any previously active identity.
(push)
(assert alloc) (assert (select active i))
(assert (= i nf))
(check-sat)
(pop)
; No allocations at exhaustion.
(push)
(assert (= frontier cap)) (assert alloc)
(check-sat)
(pop)
; Retirement remains available at exhaustion for valid empty issuer.
(push)
(assert (= frontier cap)) (assert (= op 1))
(assert auth) (assert empty) (assert (<= 1 target frontier))
(assert (select active target))
(assert (not (and retire (= nf frontier) (not (select na target)))))
(check-sat)
(pop)
; Nonempty or unauthenticated issuer cannot retire.
(push)
(assert retire) (assert (or (not auth) (not empty)))
(check-sat)
(pop)
; A previously retired identity cannot become active again.
; Arbitrary historical identity i must be at or below the frontier.
(push)
(assert (<= 1 i frontier)) (assert (not (select active i)))
(assert (select na i))
(check-sat)
(pop)
; Retirement has no effect on another issuer.
(push)
(assert retire) (assert (not (= i target)))
(assert (not (= (select na i) (select active i))))
(check-sat)
(pop)
; Denied operations leave the complete allocator unchanged.
(push)
(assert (not alloc)) (assert (not retire))
(assert (or (not (= nf frontier)) (not (= na active))))
(check-sat)
(pop)
; Witness: last available issuer can be allocated.
(push)
(assert alloc) (assert (= frontier (- cap 1)))
(assert (= nf cap)) (assert (select na nf))
(check-sat)
(pop)
; Witness: valid retirement at exhaustion with another active issuer.
(push)
(assert (= frontier cap)) (assert retire)
(assert (<= 1 i frontier)) (assert (not (= i target)))
(assert (select active i)) (assert (select na i))
(check-sat)
(pop)
; Mutant: wrap to identity 1 at exhaustion; a historical ticket matches.
(push)
(assert (= frontier cap)) (assert (= ticket 1))
(assert (<= 1 ticket frontier))
(check-sat)
(pop)
; Mutant: rewind frontier on retirement; next allocation reissues target.
(push)
(assert retire) (assert (= target frontier))
(assert (= (+ (- frontier 1) 1) ticket)) (assert (= ticket target))
(check-sat)
(pop)
; Mutant: require allocator capacity for retirement, stranding active issuer.
(push)
(assert retire) (assert (= frontier cap)) (assert (not (< frontier cap)))
(check-sat)
(pop)
; Mutant: two independent allocators share identity namespace and frontier.
(push)
(assert alloc) (assert (= ticket (+ frontier 1))) (assert (= ticket nf))
(check-sat)
(pop)
