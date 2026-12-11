# Experimental canonical scalar CFG evidence

`orescranelift --index-cfg-v1 SOURCE LOGICAL.atto` uses the checked
linked scalar graph from parse_linked_native and linked_native::validate,
on current main. It exports the existing atto-index-scalar-cfg-v1 wire
format rather than an alternate SSA protocol. Integer and Boolean values,
lexical locals, checked add/subtract/multiply, typed comparisons, Boolean
not/XOR, positional calls and conditional join block arguments are
supported by the authored adapter. Unsupported short-circuit expressions,
named reductions, tuples and other forms reject. Explicit exceptional
edges are not modeled. Source/output <=1 MiB, 65 functions, 16 parameters
per function, 128 total blocks, 4096 definitions, 16384 uses. Logical units share the lossless UTF-8 declaration identity contract; the overall output budget still applies. No guest dependency added.

Native compiler emission uses signed-overflow instructions for the checked
arithmetic labels. The adapter and native regression tests are authored
but NOT_EXECUTED (local Rust/Cargo unavailable). No actual Cranelift
compiler, guest, arithmetic trap equivalence or G8 certification claim.

## Checked arithmetic guest correlation (candidate)

New `tests/index_cfg_checked_arithmetic_aot.rs` uses the same six public scalar source forms as JS #404. Add/subtract/multiply and intermediate-overflow CFG operations are correlated to actual native objects linked at -O0/-O2 with the existing checked scalar status ABI. Division is explicitly denied by this CFG projection while the ordinary AOT lane must still execute its positive and zero-divisor controls. No check elision, no proof admission and no cross-backend parity claim until exact-head execution. Run `cargo test --locked --test index_cfg_checked_arithmetic_aot -- --nocapture` on an admitted native runner.

## Linked AOT stack

#300 is stacked on #304 at b02f4202429340471114e689f8cc3df8b8ebd8e0. The combined test validates CFG operand identities and exact source digest on the same four dynamic-operand sources used for actual linked object builds, then checks cold/warm native guest execution and checked intermediate overflow with untouched output. The three positive SHA-256 values are pinned to the executed Rust/JS pair run 46553881181. No JIT fallback or proof authorization. The dedicated CI requires all eight combined guest executions, separate from the single-entry boundary matrix. #304 must be qualified and merged independently before retargeting #300 to main. New exact stack execution required.
