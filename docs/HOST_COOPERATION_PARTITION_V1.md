# Host cooperation partition v1

Host-only arithmetic component for a future compiler/runtime cooperation seam. Port of the Wasm host gate from [Wasm #437](https://github.com/atto-lang/atto-runtime.wasm/pull/437) and its [reference proof #438](https://github.com/atto-lang/atto-runtime.wasm/pull/438). Production logic is the same; comments, formatting and test receipt are adapted. The SMT file is byte-identical to the upstream proof blob 2834b3ac9a685b74c89c5f3bf409f3cfcf61b581.

- Every committed backedge advances a task-owned 128-unit phase. Actual redispatch resets only fairness (512), not phase or hard fuel.
- The first partial segment contributes its exact length; saturation occurs after charging it. Count cannot decrease before a real dispatch reset.
- Exclusive Rust mutable access serializes the gate. It is neither a scheduler ownership protocol nor a guest-callable authority.
- Poll eligibility does not authorize suspension while a borrow, critical section or native frame is live. Hard fuel, watchdog and isolation remain separate.

The host tests enumerate 16,256 partition cases and 18,726,912 transitions per configuration, plus million-tick and near-saturation controls. The solver checks six inductive arithmetic obligations and four SAT controls. This is not evidence of guest compilation, optimized CFG checkpoint coverage, cancellation, time/debt parity, arbitrary concurrency or hard tenant enforcement. The module is exported for trusted host use but is not wired to any source compilation path. Keep unsupported guest features fail closed.
