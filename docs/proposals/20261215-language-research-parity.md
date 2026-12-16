# Austral, Koka, Pony and D qualification

Status: proposed / NOT_EXECUTED. Tracks #1118.

Canonical proposals: https://github.com/atto-lang/atto-spec/pull/866, https://github.com/atto-lang/atto-spec/pull/867, https://github.com/atto-lang/atto-spec/pull/868, https://github.com/atto-lang/atto-spec/pull/869.

## Required case matrix

| Case | Positive | Negative |
|---|---|---|
| Linear resource | Both branches resolve | One branch leaks; double consume |
| Capability | Narrow delegated authority | Escalation or unauthorized I/O |
| Arithmetic | Explicit checked/wrapping/saturating | Silent overflow in checked mode |
| Effects | Callback row substitution | Undeclared transitive effect |
| Handler | One-shot deterministic resume | Duplicate linear continuation |
| Reuse | Unique allocation, no live loan | Alias or pending device access |
| Actor transfer | Successful move; failed send returns ownership | Sender use after move |
| Immutable sharing | Deep immutable graph | Mutable reachable alias |
| Closure | Safe capture | Escape of actor-local borrow |
| CTFE | Deterministic bounded computation | Forbidden I/O or budget exhaustion |
| Introspection | Canonical layout and serializer | Incompatible schema/layout |
| Allocation | Explicit noalloc path | Hidden allocation in callee |
| Cleanup | Exactly once on success/failure/cancel | Double resolution or early reclaim |
| Trusted boundary | Audited contract | Unsafe escape into restricted actor |
| Fusion | Preserve order and early termination | Reordered observable effects |
| ABI/specialization | Equivalent specialized result | Layout or calling convention mismatch |

## Repository deliverables

Inventory existing frontend, IR and runtime support; map each case to implementation and tests before adding syntax. Compare optimized and baseline execution; qualify target-specific ABI and host GC constraints.

Report VERIFIED/PARTIAL/FAILED/NOT_EXECUTED/UNSUPPORTED/NOT_IMPLEMENTED per case and target. Do not claim implementation from this document. Preserve full AOT, explicit effects, zero-GC-capable profiles and single/multithread parity.
