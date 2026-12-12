# Automatic inlining and zero-cost abstractions (draft proposal)

Status: proposed; no implementation or conformance claim.

## Repository scope

Audit SSA lowering and available inliner; implement bounded forwarding resolution before code generation; inspect CLIF and emitted calls.

## Shared contract

Resolve statically known trivial forwarding calls without duplicating the callee body. Preserve exactly-once argument evaluation in source order using temporaries; preserve conversions, ownership, drops, exceptions, observable effects and ABI. Reject unresolved targets and recursive forwarding cycles. Do not bypass actor dispatch, synchronization, permission checks, suspension or hot-load indirection. Preserve exported/address-taken wrappers unless independently proven removable. Full inlining is a separate bounded cost-based pass; devirtualization requires a proven target or valid guarded fallback.

## Acceptance gates

- [ ] Audit existing implementation and document actual pass locations and supported modes.
- [ ] Positive cases: direct forwarding, transitive chains, constant insertion, reordered arguments, generic specialization where legal.
- [ ] Negative cases: side effects, recursion, ownership/drop differences, dynamic dispatch, hot reload, actor and async boundaries.
- [ ] Compare optimized and unoptimized results and effect traces; verify structural elimination at eligible call sites, not merely equal exit codes.
- [ ] Model forwarding graph termination and evaluation/effect equivalence; document assumptions and bounded versus unbounded proof scope.
- [ ] Measure call count, code size and compile time; bound inlining growth.
- [ ] Publish exact commit and test evidence; do not mark parity from downstream optimizer availability alone.

Coordinate with atto-lang/atto-spec and atto-lang/atto-platform-conformance. HDL uses target-specific equivalence rather than software call-count requirements.
