# Cranelift backend strategy: fast compilation and bounded native code generation

**Status: DRAFT architecture and acceptance plan.** This document does not claim that every listed optimization, source feature, JIT mode, or AOT mode is implemented. Implementation status must be established by exact-head executable tests.

## 1. Backend charter

Cranelift is Atto's **fast-compilation backend**. It should prioritize short compile latency, predictable incremental work, useful native code, and a compact maintenance surface. It is the default choice for development builds, rapid feedback, bootstrap work, and workloads where compile latency matters.

It is not required to reproduce every aggressive LLVM transformation. Expensive whole-program optimization, speculative data-layout search, or long-running profile-guided compilation belongs in other profiles unless measurement demonstrates a clear benefit here.

## 2. Shared frontend contract

Cranelift consumes shared Atto typed HIR/MIR and must not independently redefine source-language types, overload resolution, Option/Result, checked arithmetic, exception semantics, ownership, borrow validity, alias facts, escape/lifetime facts, actor isolation, observable ordering, memory-model semantics, or ABI contracts.

The frontend should lower source semantics once. Backend adapters may reject unsupported IR explicitly; they must not silently approximate a semantic contract.

## 3. Proposed pipeline

Atto source → typed HIR → verified MIR/SSA → bounded scalar passes → Cranelift IR (CLIF) → Cranelift legalization/codegen → object/native artifact → link.

Keep target-independent facts in Atto MIR until consumed. Cache keys must include source and dependency digests, compiler revision, Cranelift version, target triple, CPU feature set, ABI/runtime version, and relevant optimization options.

## 4. Optimization policy

### Always-on, bounded passes

- Constant folding and propagation.
- Dead-code and unreachable-block elimination.
- Copy propagation and local value numbering where supported.
- Checked arithmetic lowering that preserves the Atto overflow contract.
- Direct-call lowering and inexpensive, bounded inlining.
- Control-flow simplification and branch folding.
- Ownership-informed elimination only when shared analysis supplies a proof.
- Register-pressure-aware lowering and normal Cranelift register allocation.

### Opt-in or measured passes

- Small-function inlining with code-size and compile-time budgets.
- Basic loop canonicalization/unrolling when budgets permit.
- SIMD lowering for proven independent loops and supported target features.
- Profile-guided hot/cold layout only when profiles are exact-build-compatible.

Do not make aggressive polyhedral search, whole-program speculative specialization, or automatic runtime layout migration a Cranelift requirement. The shared frontend may supply a selected physical layout.

## 5. Data layout and memory behavior

Build on the existing [owned layout planner](OWNED_LAYOUT_PLANNER.md), which documents bounded scalar AoS/SoA planning and explicitly limits its claims. Do not rewrite it as a new planner. Follow-up implementation should:

1. Preserve checked size arithmetic, address-width limits, quotas, and plain-scalar restrictions.
2. Represent layout decisions explicitly in typed MIR and backend-neutral fixtures.
3. Add AoSoA only with a separately specified stride/alignment and bounds contract.
4. Keep ABI-visible, FFI, serialized, mapped, and device layouts fixed unless the source opts into a compatible contract.
5. Emit native code and verify actual field loads/stores before claiming layout lowering support.

A layout recommendation or host planner test is not evidence of guest execution or performance.

## 6. Incremental compilation and runtime specialization

Build on [INCREMENTAL_COMPILATION_V1.md](INCREMENTAL_COMPILATION_V1.md). Incremental cache entries must be immutable and provenance-bound. Do not reuse raw executable pointers across process or code-generation lifetimes.

Initial profile strategy:
- Debug/development: low optimization cost, fast codegen, incremental cache.
- Release: bounded local optimization.
- PGO: separate opt-in build using compatible, versioned profiles.
- JIT: only where explicit host/runtime policy enables executable memory and resource limits.

Strict AOT must remain a true AOT path, with no hidden interpreter/JIT fallback. Browser output is a separate WebAssembly target, not native Cranelift machine code.

## 7. Verification and performance gates

Every optimization needs a semantic differential fixture against shared reference semantics or another validated backend; positive and negative cases for overflow, aliasing, bounds, alignment, and lifetime; exact output/diagnostic comparison where required; generated CLIF or machine-code evidence for codegen claims; and compile-time, code-size, and execution measurements.

Benchmark cold and warm incremental compilation, scalar integer/floating workloads, branches, call-heavy workloads, AoS/SoA/AoSoA scans where admitted, sequential/random memory access, SIMD-positive and negative/tail/misaligned cases, and actor dispatch/mailbox workloads.

Record compiler revision, backend version, target CPU/features, flags, machine, sample count, median and spread, and raw counter availability. Measure wall time, cycles, instructions, branch misses, cache misses, allocation bytes, compile time, and binary size where supported. Instruction count alone is not a performance proxy.

## 8. Formal and semantic validation

- Validate MIR-to-CLIF lowering for checked arithmetic and control-flow edges.
- Use SMT/property tests for arithmetic and bounds-sensitive transformations.
- Differential-test scalar and vector implementations on admitted inputs.
- Treat noalias, TBAA, alignment, and dereferenceability metadata as proof-carrying claims, never nominal-type guesses.
- Preserve PASS, FAIL, NOT_EXECUTED, UNSUPPORTED, and NOT_MEASURED as distinct outcomes.

## 9. Delivery sequence

1. Inventory existing MIR and CLIF lowering; publish a supported-op matrix.
2. Add deterministic compile-time and generated-code baselines.
3. Establish bounded always-on scalar optimization and exact semantic fixtures.
4. Connect existing scalar layout planning to real supported source-to-native load/store lowering.
5. Add SIMD and loop transformations behind independently measured gates.
6. Harden incremental codegen cache keys and invalidation.
7. Add optional PGO only after reproducible profile provenance exists.

## 10. Non-goals

This roadmap does not require Cranelift to become a clone of LLVM or Forge, promise peak performance on every workload, silently change public layouts, enable unrestricted JIT, or imply browser-native execution.

## Acceptance checklist

- [ ] Current supported source/MIR/CLIF operations documented.
- [ ] Shared semantics and unsupported-feature behavior fail closed.
- [ ] Existing owned-layout and incremental-compilation contracts retained.
- [ ] Exact-head executable tests cover every newly admitted lowering.
- [ ] Compile-time, binary-size, and runtime baselines recorded.
- [ ] No performance claim without repeated measurements and target details.
- [ ] No CI result counted unless actual test steps executed.
