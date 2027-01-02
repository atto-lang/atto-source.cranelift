# Objects for a fuzzer (v1)

`orescranelift emit-fuzz-nominal-object-v1 SOURCE.atto > OBJECT` compiles the same
program as `emit-hosted-nominal-object-v1` and adds calls that tell a fuzzer
which way a run went. `atto test --fuzz` uses it.

The calls are those of clang's `-fsanitize-coverage=trace-pc-guard,trace-cmp`, so
one set of hooks serves this compiler and atto-llvm:

| Call | When |
| --- | --- |
| `__sanitizer_cov_trace_pc_guard(&guard)` | a basic block starts |
| `__sanitizer_cov_trace_cmp1`, `2`, `4`, `8` `(a, b)` | before two integers of that many bytes are compared |

Whoever links the object defines them. Two things differ from clang:

- Nothing calls `__sanitizer_cov_trace_pc_guard_init`. The guards are the exported
  array `uint32_t atto_fuzz_guards_v1[]`, zero at the start, and
  `uint64_t atto_fuzz_guard_count_v1` says how many there are.
- There is one guard for each block of Cranelift's input, not for each edge, and no
  `__sanitizer_cov_trace_switch`: this compiler turns a `match` into comparisons.

## Array accesses

`emit-race-nominal-object-v1` adds these calls instead, and
`emit-fuzz-race-nominal-object-v1` adds both kinds. `atto test --race` uses them to
see which elements of an array a receive read. They are those of clang's
`trace-loads,trace-stores`:

| Call | When |
| --- | --- |
| `__sanitizer_cov_load8(address)` | before an element, or the length, of an array is loaded |
| `__sanitizer_cov_store8(address)` | before an element is stored |

Clang calls them for every load and store. Here only accesses to arrays in
generated code have them; all other accesses to arrays are calls into the runtime.

The hooks get copies of values and cannot change the program. Blocks that the
compiler adds itself, such as depth checks and cleanup, have guards too. The object of
`emit-hosted-nominal-object-v1` does not change.

`src/nominal_module.rs` adds the calls in one place, just before a function
becomes machine code. The counters of [coverage objects](coverage-object-v1.md) are
something else: those belong to lines of the source.
