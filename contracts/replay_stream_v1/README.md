# AttoLang replayable byte stream — oreslang-source.cranelift conformance admission

**Status, 2026-11-01: source fixtures staged, NOT validated or enabled.** The current oreslang-source.cranelift backend is not certified to compile or execute this userland stream. Do not treat a successful source contract/host mock test as a native guest pass.

Canonical implementation and contract: https://github.com/ores-truffle-oreslang/oreslang-source.java/pull/2445
- `stdlib/replay_stream.atto`
- `examples/native-replay-stream-contract.atto`
- `docs/REPLAYABLE_BYTE_STREAM_V1.md`

This directory contains exact-copy `replay_stream.atto` and the same 80-check AttoLang guest `native-replay-stream-contract.atto` with only its relative module import path changed. They are **conformance targets**, not supported compiled APIs or proof that the parser/runtime accepts them.

## Obligations before enabling

1. Compile the actual guest with oreslang-source.cranelift, using the exact candidate Git commit and compiler/source SHA. If constructs are unsupported, reject them with a deterministic diagnostic and no executable artifact. Record `unsupported`, not `passed`.
2. Actually execute the compiled guest (not JavaScript/Python/Rust emulation, host-only assertions or Java/GraalVM fallback). Verify 80 unique `REPLAY-PASS|...` receipts, one `REPLAY-CONTRACT-DONE`, exit 0, and source/compiler hash.
3. Ensure `Array<int>` indexed writes/reads, class member mutability, `Result<T,E>`, import resolution, module constructors and bounded storage respect the same observable semantics. Prevent unbounded allocations/aliasing and silent wraparound.
4. Add runtime transport + actor ownership tests for physical backpressure, authenticated cumulative ACK, stale-incarnation rejection, cancellation and race-safe release. No actor state loan/critical section crosses an await; no blocking codec/socket call on scheduler carriers.
5. For media, add decoder/encoder conformance with real native adapter or permitted host import, bounded frame queue, codec state and keyframe resync, damaged/partial access units, reconnect and replay-window expiry. Failing to support a codec must be typed `UnsupportedCodec`, not a fake decoded frame.
6. Report actual executed CI job step list; `steps=[]`, `steps=null` or runner_id=0 are runner-admission failures and provide no test evidence. Keep the PR draft until stepful exact-head native verification and independent review.

## Semantic invariants

- 2,097,152 is a **logical payload-byte capacity**, not RSS. The current reference stores bytes as `Array<int>`; do not advertise 2 MiB physical memory or zero-copy until byte-addressed native storage and allocator quotas are measured.
- Bytes are indexed by monotonic stream offset. The required invariant is `0 <= floor <= acked <= sent <= produced`; floor may be strictly below acked. No unACKed byte is overwritten.
- Reconnect uses an authenticated receiver-contiguous committed offset and stream/session incarnation, not TCP write completion. Duplicates are idempotently deduplicated by the receiver.
- Requests before the retained floor fail `ReplayWindowExpired`; requests beyond produced data fail `OffsetNotProduced`; stale actor generations fail `StaleGeneration`; unACKed capacity exhaustion fails `Backpressure`.
- In-memory replay survives network disconnection only while the actor/process remains alive. Actor crash recovery requires durable/replicated video segments and persisted stream metadata.
- `Result.Err` retains the error; `trap` is lossy and should not drive retry decisions. Panic/cancellation remain distinct terminal effects.

**Nothing in this fixture grants a codec, raw socket, FFI handle, network capability, or cross-tenant access.**

## Additional v1 admission checks (source-only, not executed)

The shared guest fixture now contains 80 unique `REPLAY-PASS|...` assertions. The seven added checks cover regressive/duplicate transport send markers, idempotent repeated ACKs, negative and oversized read requests, and invalid trailing byte rejection without advancing the produced watermark. These are candidate AttoLang guest checks, **not** compiler, actor, codec, or NativeAOT execution evidence. No private-source CI mirroring is authorized under the current incident hold.

## December 2 shared Java-qualified reference

The fixture follows the actual 80-check JVM receipt at https://github.com/benefactor-cc/atto-ci/actions/runs/46973517296/job/143794533420: backpressure is checked before ACK, each consumed append payload is fresh, imports have explicit `.atto` suffixes, and the replay library uses canonical `Integer.rem`. The identical ACK-order SMT reference has five UNSAT and two SAT control results. This backend is NOT_EXECUTED for the guest; source alignment and a reference-model pass do not establish native execution, AOT, zero-GC or transport correctness.
