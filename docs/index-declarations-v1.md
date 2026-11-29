# AttoIndex declaration facts v1 (pilot)

`orescranelift --index-facts-v1 SOURCE LOGICAL_UNIT` emits host-side JSONL
after the existing closed linked-native parser and whole-program validator
accept the source. This is a restricted root int/bool scalar graph; it does
not perform package lookup or invoke alternate source rewriting/lowering.
A zero-argument int main is required by the linked-native validator. The
logical unit is a canonical UTF-8 workspace-relative identity, not a physical filename: no required suffix or producer-specific 1024-byte limit. It is not normalized and excludes empty/dot/traversal components, colon, backslash and control characters. Fact stream budgets are separate from identity admission. JSON escaping preserves the exact key. No source text
scanning reconstructs function or parameter metadata.

The output binds the exact admitted UTF-8 bytes to their SHA-256, preserves
ordered value parameters and marks every function partial with unknown spans.
Body/ownership/effect facts and compiler build attestation are not supplied.
No native object, JIT execution or guest runtime changes occur during indexing.
This does not qualify native AOT or zero GC.

Tests: `cargo test --bin orescranelift index_declarations_v1` and
`cargo test --test check_mode index_facts_cli`. The shared portable scalar-chain
has source digest 0f1e58f6498709a43f27e086211ab9cf9290ea8b01ec2c7678326669c1472ea6.
The tests check real accepted/rejected compiler inputs, bool and ordered
parameters, deterministic facts and ordinary CLIF output stability. Fresh
compiler execution and full AOT artifact parity remain pending.
