# Stackless continuation execution and stack safety

Status: proposed normative architecture; not implementation or qualification evidence.

## Required baseline (P0)
- Rust-style stackless suspension is mandatory for Tier-1 default execution. Each task owns logical suspended state, not a mandatory persistent native stack. No mandatory allocation per await. Preserve existing atto-spec syntax and explicit suspension effects.
- Lower suspension into explicit resume states and live values; validate ownership, borrows, stable storage and cleanup. No references to expired worker stack frames. Actor-owned mutable state remains isolated; migration requires exclusive execution and appropriate publication.
- Use iterative dispatch/trampolines for potentially unbounded continuation chains, including ready-future chains, completion callbacks and cancellation unwinding. Stackless alone does not prevent recursive poll/resume overflow.
- Bound synchronous guest call depth and native stack usage separately; use iterative compiler/evaluator traversals or checked depth limits. Enforce guaranteed tail-call elimination. Do not rely on catching native stack overflow for actor isolation.
- Charge actor/task frame counts and bytes before allocation, with overflow-safe accounting and rollback. Exhaustion must produce a defined supervised failure, reclaim resources exactly once and preserve healthy siblings/control plane. Reserve cleanup capacity; fence stale wakeups and generations. No mandatory GC for continuation management in zero-GC profiles.
- Preserve semantics in single-worker and multi-worker modes, AOT and supported target profiles. Stackful execution is optional experimental only, never a baseline substitute. Polling versus direct resume is an implementation choice.

## Qualification
Compile real canonical positive/negative .atto guests using existing syntax: ready/pending await, deep nested suspension, synchronous and mutual recursion, cancellation/completion races, stale wakeups, migration, quota exhaustion, sibling and supervisor survival on one worker, low native stack, cleanup and tail recursion. Include mutation controls removing budget or exclusive-resume guards. Verify no lost wakeups, double resume, use-after-free, double cleanup or escaped worker stack references. Record exact head/tree, target, mode, actual executed steps and outputs. Zero-step CI is NOT_EXECUTED; host models are not compiled guest certification.

## P1 optimization
Actor-local pooling, liveness-based packing, frame fusion/inlining, tail continuation reuse, ready fast path, direct resume, logical traces, worker-local queues/work stealing and bounded storage. Benchmark memory, allocations, latency and throughput against Rust and Go; do not assume superiority.

## Motivation
[Java regression #452](https://github.com/atto-lang/atto-source.java/issues/452) recorded control-plane StackOverflowError involving recursive evaluator suspension analysis. Stackless guest lowering alone does not fix that traversal. [Spec #620](https://github.com/atto-lang/atto-spec/issues/620), [conformance #1677](https://github.com/atto-lang/atto-platform-conformance/issues/1677), [stack budget #200](https://github.com/atto-lang/atto-platform-conformance/issues/200).

## Repository-specific direction
Cranelift: explicit frame ABI, iterative resume and native stack bounds.
