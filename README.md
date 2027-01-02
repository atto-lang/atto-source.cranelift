> **AI agent instructions (organization-wide):** Before working on code, issues, or pull requests, read and follow the [organization `AGENTS.md`](https://github.com/atto-lang/.github/blob/main/AGENTS.md), including its **merge-first stealth-development policy**. Honor any repository-local `AGENTS.md`, explicit holds, and GitHub-enforced rules.

# atto-source.cranelift

## Guest execution requirements

[Atto execution policy](https://github.com/atto-lang/atto-spec/pull/951) requires **full guest AOT** even during development and debugging. OresVM dispatches compiled entries. No Atto interpreter, first-use compilation or fallback is permitted. Reject unsupported paths before emitting executable code.

JIT may only optimize existing compiled paths or instrument authorized side effects such as logs and traces. Sealed images forbid both forms of JIT. Test the same artifact with JIT disabled first. Compare results, errors, application effects and cleanup after enabling and removing optional probes. Qualify guest and process zero-GC separately.

**Dependency linkage and call dispatch are independent.** Static linkage includes a dependency in the image. Dynamic linkage binds an authenticated, ABI-compatible precompiled module before its initializers run. Either can use a fixed call target or select among admitted compiled targets at runtime. For example, a shared library can export one fixed function, and a static executable can use a vtable. Mixed linkage chooses per dependency. Sealed builds require static guest linkage but still permit closed dynamic dispatch. Neither choice authorizes runtime compilation or live rebinding. Only actors may upgrade under the separate generation protocol. See [package linkage](https://github.com/atto-lang/atto-spec/blob/main/language/package-linkage-profiles-v1.md).

The stage-0 scalar JIT below is an experiment outside the deployment contract. Require a linked AOT executable and compiler-free execution before claiming support. Object emission alone is insufficient.


Cranelift-based code generation and native compilation backend for AttoLang.

## Native backend design role

**Rapid native engine — Cranelift.** Motto: “Write, compile, execute.” Cranelift is the fast-iteration backend: prioritize compilation latency, compiler footprint and rapid dynamic execution over aggressive optimization or extensive adaptive runtime policy.

Prefer compact core/alloc/std-lib implementations with predictable, lightweight defaults and explicit optional tuning. Incremental compilation, interactive tooling, embeddable execution, precompiled hot-loading and AOT code generation with optional optimization are design priorities; sealed AOT must never fall back to runtime compilation.

Forge is the opinionated adaptive production backend; LLVM is the precision and predictable-resource backend. See [Forge](https://github.com/atto-lang/atto-source.forge), [Cranelift](https://github.com/atto-lang/atto-source.cranelift), and [LLVM](https://github.com/atto-lang/atto-source.llvm).

### Shared contracts and profile boundaries

- One language: [atto-spec](https://github.com/atto-lang/atto-spec) defines observable semantics; portable core, alloc and std-lib APIs remain shared through [atto-common-source](https://github.com/atto-lang/atto-common-source). Backend selection must not silently change ownership, actor isolation, message ordering, error behavior or permission enforcement.
- Runtime policy and backend are separate axes. Defaults may vary, but explicit constraints must be honored or rejected with a diagnostic; unsupported capabilities must be reported, not emulated silently. Profile names and capabilities belong in [atto-target-profiles](https://github.com/atto-lang/atto-target-profiles).
- Automatic resource decisions must remain within explicit budgets and preserve cancellation, backpressure, lifecycle and exactly-once cleanup. Zero guest tracing-GC and process zero-GC are different claims. Sealed full guest AOT forbids runtime source compilation and silent interpreter/JIT fallback; see the [controlled dynamism policy](https://github.com/atto-lang/.github/blob/main/docs/AOT_ZERO_GC_DYNAMISM_POLICY.md).
- **Verification priorities:** Prioritize equivalence of JIT and AOT lowering, bounded compilation resources, generation-safe code replacement and differential guest execution. Measure cold/warm compile latency, compiler RSS and artifact size separately from guest throughput.
- Require exact-head positive and negative guest receipts, named toolchains and targets, nonzero executed steps, and separately identified host/model tests. A bounded model check is not an unbounded implementation proof.

**Roadmap, not current feature support:** these priorities describe the intended architecture, not implemented APIs, measured performance rankings, or certified parity. The existing implementation and evidence sections below remain authoritative about present scope.

## Naming and specification migration

This is the canonical [AttoLang backend repository](https://github.com/atto-lang/atto-source.cranelift). Use `.atto` for portable AttoLang source and update local remotes to `https://github.com/atto-lang/atto-source.cranelift.git`; do not use historical repository links or naming in new examples.

- **Normative grammar and semantics:** [atto-spec](https://github.com/atto-lang/atto-spec). Check the current versioned contracts for ownership operations (`borrow!`, `take!`, `share!`, `copy!`, `copy!!`), implicit argument borrowing, `lt!` binders, `eq`/`neq` value equality, `susp` effects and file/module `define const`. These are *specification targets*, not claims of executable support in this backend.
- **Positive and negative guest execution evidence:** [atto-platform-conformance](https://github.com/atto-lang/atto-platform-conformance) and [atto-compilers-parity-testing](https://github.com/atto-lang/atto-compilers-parity-testing). Report `passed`, `failed`, `unsupported` or `not executed`, and pin exact compiler, source tree, target and toolchain.
- **Portable shared sources and target constraints:** [atto-common-source](https://github.com/atto-lang/atto-common-source) and [atto-target-profiles](https://github.com/atto-lang/atto-target-profiles). Keep backend-specific gaps explicit, and do not infer guest parity from host tests or zero-step CI runs.

## Scope

This repository is the AttoLang ecosystem home for:

- Native code generation experiments, runtime ABI integration, and comparison against primary backends.
- Compatibility with the [canonical language specification](https://github.com/atto-lang/atto-spec) where applicable.
- Evidence-based tests, benchmark results, and cross-backend conformance reporting.

## Architecture and compatibility

AttoLang is designed around actors, explicit ownership, and portable concurrency semantics. Backend-specific optimizations must not silently change the shared language contract. Runtime capabilities, target restrictions, and unsupported features should be documented explicitly.

## Building and testing

Consult the checked-in source tree and CI workflows for verified commands and supported targets. Add target-specific build instructions and exact-head execution results as they become available; do not treat a passing host-unit test as proof of guest-language conformance.

## Project status

This README describes the repository's intended responsibilities. Feature support and release readiness must be established from implementation, tests, and CI evidence rather than this description alone.

## Related repositories

- [AttoLang organization](https://github.com/atto-lang)
- [Language specification](https://github.com/atto-lang/atto-spec)
- [Platform conformance](https://github.com/atto-lang/atto-platform-conformance)
- [Commercial infrastructure](https://github.com/atto-co)

## Repository ownership and contribution routing

See [shared standard-library adoption](docs/SHARED_STDLIB_ADOPTION.md) for source ownership, pinned integration and this backend’s rollout.

**Belongs here:** Cranelift code generation, ABI lowering, compiled guest smoke tests, runtime integration and independent backend differential evidence.

**Belongs elsewhere:** LLVM-specific IR and codegen in atto-source.llvm; other backend implementations in their respective atto-source.* repositories.

**Security and portability boundary:** Keep source semantics/ownership checks ahead of codegen; contain actor traps and memory bounds, prevent stale generation handles, and require native guest receipts.

AttoLang is the canonical project identity. Use `.atto` source and `atto-*` naming for all new documentation and portable library code. This README defines scope, not feature readiness.

**Acceptance:** name exact source SHA/tree, runtime/toolchain, positive and negative checks and execution receipt before claiming support. Host-only tests and empty CI steps do not prove guest execution.


## Imported executable stage-0 scalar compiler (not complete AttoLang)

The canonical repository now contains the original **Rust/Cranelift** experimental signed-64-bit scalar JIT copied from [oreslang-source.cranelift](https://github.com/ores-truffle-oreslang/oreslang-source.cranelift) (historical Oreslang predecessor; current project: [atto-lang/atto-source.cranelift](https://github.com/atto-lang/atto-source.cranelift)) at source commit `d4acaf1dc36117b09d6a765665c17d55bea6c18b`. The copied compiler and Rust tests retain historical `orescranelift` binary identifiers and `.ores` fixture bytes for compatibility; `.atto` scalar compilation is exercised by Rust tests. The portable language contract is [atto-spec](https://github.com/atto-lang/atto-spec).

AttoLang uses `atto` for the developer CLI and `attoc` for the compiler CLI where implemented; these stage-0 backend commands are compatibility checks, not evidence that either canonical CLI is exposed by this backend. The `.ores` fixture below is intentionally historical; new sources use `.atto`.

To attempt the exact-head native checks on a Rust-enabled host:

```sh
cargo test --locked --all-targets
cargo run --locked -- run tests/fixtures/clients-scalar-v1/01-precedence.ores
cargo run --locked -- ir tests/fixtures/clients-scalar-v1/01-precedence.ores
```

**Evidence status:** these commands are test instructions, not a claim they ran successfully in this canonical repository. The [native GitHub Actions workflow](.github/workflows/native-cranelift.yml) must show assigned jobs, nonzero executed steps, native guest results and an exact source SHA before recording any capability as passed. A mirror in another private organization requires the same blob SHA proof and explicit runner logs. The repository inventory remains `NOT_CERTIFIED` with `not_executed` statuses until then.

This compiler does **not** currently support full AOT, actor-language compilation, untrusted-isolate sandboxing, ownership-bang lowering, the complete Atto parser, or five-backend parity. It is a stage-0 **trusted** scalar JIT, not a substitute for LLVM/Forge/Java backend verification. No Python scripts or test harnesses are imported.

`tests/continuation_admission.rs` exercises the mutex-wait refusal in JIT, IR
and object-emission modes. Enabling guest mutex waits requires a scheduler
with generation-checked continuations and the
[cooperative deadlock conformance cases](https://github.com/atto-lang/atto-platform-conformance/blob/main/contracts/cooperative-deadlock-v1.json).

### Scalar AOT objects and scoped spans

`emit-object file.atto > guest.o` compiles a verified scalar function to a
relocatable object for the host target. The following exported symbol retains its historical Oreslang ABI spelling for compatibility (not the current project name). Link it to a native host that calls
`int32_t oreslang_scalar_entry(int64_t a, int64_t b, int64_t c, int64_t d,
int64_t *result)`. Supply the declared source arguments in order and pad
unused arguments with zero. Status 0 writes a result. Status 1, 2 or 3
signals checked overflow, division by zero or a negative exponent.

`emit-hosted-text-object-v1 file.atto > guest.o` emits a checked linked
scalar program that uses immutable UTF-8 text, including concatenation and
literal replacement. Build the corresponding static runtime provider with
`rustc --edition 2024 --crate-type staticlib --crate-name atto_link_text_v1 native/linked_text_v1_runtime.rs --print native-static-libs -o libatto_link_text_v1.a`.
Link the object and that archive with a native host using the same entry
ABI and the native library flags printed by `rustc`. The entry owns a
bounded synchronous text region and releases it on success or checked
failure. Status 10 indicates text-operation or region failure. This mode
supports the linked scalar text profile, including imported functions.

The scalar body admits nested and fallthrough
`using telemetry.span("checkout") as span { ... }` scopes with literal names.
The object references the legacy Oreslang ABI symbols `ores_native_telemetry_span_begin` and
`ores_native_telemetry_span_end` when the guest uses spans. Link those
symbols from a compatible hosted runtime. The compiler closes live scopes
before returning a result or a checked error status.

`run-traced file.atto [i64 args...]` runs the scalar JIT and writes bounded
span receipts to stderr. Ordinary `run` defaults to recording off. The
`full-aot` command remains reserved for executable linking and whole-program
closure.

Current scoped spans are brace-delimited; runtime local initializers and inline-prefix composition with scoped spans remain unsupported. Full executable linking remains denied.

<!-- shared-stdlib:begin -->
## Shared core, alloc and std source

Portable library code for this compiler is maintained once in
[atto-lang/atto-common-source/stdlib](https://github.com/atto-lang/atto-common-source/tree/main/stdlib)
and shared by every `atto-source.*` compiler. The target is that 50–80% of this
repository's `core`, `alloc` and `std` code comes from there
([plan](https://github.com/atto-lang/atto-common-source/blob/main/docs/STDLIB_SHARING_PLAN_V1.md)).

* **Write new portable library code in atto-common-source, not here.** That covers
  algorithms, data structures, policies, codecs and checked arithmetic written in Atto.
  This repository keeps only compiler-specific code: compiler primitive bindings,
  runtime adapters, backend-only exports (an `extension`) and workarounds for a
  language feature this compiler lacks (a `variant_reason` naming the feature).
* **Files listed in [`vendor/atto-stdlib/lock.json`](vendor/atto-stdlib/lock.json) are
  pinned copies.** Fix them in atto-common-source, then update the pin. CI rejects
  local edits to them.
* Before adding a library file, check whether atto-common-source already has it.
  Never copy a library file from another compiler. Move it to atto-common-source instead.

```sh
T=../atto-common-source/tools/atto-stdlib/Cargo.toml
cargo run -q --manifest-path "$T" -- --compiler . sync --upstream ../atto-common-source --revision <common-commit>
cargo run -q --manifest-path "$T" -- --compiler . check --upstream ../atto-common-source
cargo run -q --manifest-path "$T" -- --compiler . ratio --list 20   # shared fraction and largest local files
```

Pinned at atto-common-source `f3a44e2a`: 34 shared units, 63.9% of library code lines.
For extensions, variants and the lock format, see
[shared core, alloc and std source](https://github.com/atto-lang/atto-common-source/blob/main/docs/SHARED_STDLIB.md).
<!-- shared-stdlib:end -->

## Compiler threads

`--pthreads=N` sets how many threads the compiler itself may use, from 1 to 256. The default is 4. It can stand anywhere before a `--`. The output is the same for every N, and a bad count stops with `E_PTHREADS` and exit status 2. It does not change how many threads the compiled program uses.

Machine code for nominal programs, linked scalar modules, and HTTP and event-sourced actors is made by up to N threads, one function at a time each. Reading, checking and writing the object stay on one thread, as do the profiles that hold a single function. With `--pthreads=1` the compiler starts no threads.
