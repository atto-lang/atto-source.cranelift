# CPU cache locality and single-threaded scheduler parity

Owner-directed backend implementation target, 2026-12-09. Canonical shared contract: [atto-spec #603](https://github.com/atto-lang/atto-spec/pull/603), [merged threading contract #95](https://github.com/atto-lang/atto-spec/pull/95), [NUMA proposal #537](https://github.com/atto-lang/atto-spec/pull/537), [LLVM reference #1932](https://github.com/atto-lang/atto-source.llvm/pull/1932). This document records requirements, not implemented support.

## Both execution modes

- Normalize `atto run --single-threaded app.atto`, `--max-threads-per-space=1`, and `--mode=single-threaded` before startup; `atto build --single-threaded` embeds a non-relaxable AOT policy. Reject unsupported configurations before guest execution; no silent no-op.
- Single-threaded means at most one guest-executing OS thread per mutable memory space across ROOT, DATA, CONTROL, WAKE, task, callbacks and mutable guest access. No intra-space stealing or extra guest carrier. Independent private spaces may execute concurrently; shared aliases coalesce or reject. Host-only I/O may enqueue events without touching guest storage. Preserve await, timers, cooperative yield, cancellation, cleanup, serial vs ordinary actors and CONTROL progress.
- Parallel mode: sticky last-executing carrier, bounded local queues, same-core/L2/LLC/NUMA/remote ranking, package-qualified identifiers, immutable plans off hot path, no hot-path allocation, bounded age/backlog spill and independent global sweep (reference 3 locality batches then 1 global, <=63 candidates, <=512 lanes). Every peer covered within 4(n-1) valid opportunities for stable span n; not a wall-clock guarantee. Reject or fall back safely for stale/unknown topology; never cross an authorized scheduler domain or violate pinned/strict placement. No ownership authority derived from affinity.
- Preserve generation-fenced execution leases, queue credits, actor isolation, supervisor lifecycle, FFI/loan pins and existing mailbox contracts. Do not move heap pages or promise strict NUMA without a separate verified allocation policy.

## Backend-specific integration

Cranelift: integrate ranking and #800 proof work with actual dispatch and independent AOT guest execution; model results do not certify runtime.

## Qualification and telemetry

Report parser, policy lowering, runtime, compiled guest, AOT and hardware placement independently. Test aliases/conflicts, startup rejection, two CPU-bound actors, thread identity and maximum simultaneous guest threads, async progress, callback/alias denial, cancellation, no intra-space steal, stale inventory, pinned lanes, global coverage, queue age and CONTROL progress. Include intentionally broken extra-carrier and duplicate-execution controls. Record exact head, artifact SHA, actual test steps and target. Zero-step/queued/skipped = NOT_EXECUTED; no claim of full parity. Measure affinity hits, spills, migrations, cache misses, remote accesses and p99 against unpinned and Go baselines. No unmeasured speedup claims.

Track shared fixtures and receipts in https://github.com/atto-lang/atto-platform-conformance. CLI tracker https://github.com/atto-lang/atto-cli/issues/3.
