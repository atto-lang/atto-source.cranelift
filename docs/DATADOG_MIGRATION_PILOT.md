# Draft: Qualify compile latency versus native execution speed

Separate code emission, JIT initialization, first call and steady-state execution, and AOT object/link if supported. Record compiler and Cranelift versions, ISA flags and exact target, RSS and code bytes. Reuse native tagged arithmetic differential #354 and parity-testing #64 rather than build a duplicate oracle. Compare identical scalar and call workloads across optimization settings, including checked overflow and error paths. Repeated warm sessions must not reuse unvalidated artifacts after edit/config changes. First implementation: bounded timing adapter with cold and warm phases and exact guest receipts; unsupported modes non-pass.

## Dependencies and gates
Use [benchmark protocol](https://github.com/atto-lang/atto-benchmarks/pull/16), [migration replay](https://github.com/atto-lang/atto-compilers-parity-testing/pull/89) and [evidence admission](https://github.com/atto-lang/atto-platform-conformance/pull/1264). Compare like-for-like target profiles; record exact SHA and real execution. Coordinate with existing Atto and legacy PRs before implementation. This design is not implementation or tested support.
