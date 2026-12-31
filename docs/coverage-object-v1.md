# Coverage objects (v1)

`orescranelift emit-coverage-object-v1 SOURCE.atto UNIT MAP.json > OBJECT`
compiles the closed scalar profile to the same native object as `emit-object`,
plus one counter per hook of
[atto.tool-hooks.v1](https://github.com/atto-lang/atto-common-source/blob/main/docs/TOOL_HOOKS_V1.md).
The counters are compiled in ahead of time; no JIT is involved.

| Hook | Site key |
| --- | --- |
| function entry | `<name>/<arity>` |
| statement | `<fn>/site/<n>` |
| `if` or `else` arm | `<fn>/g<n>` |
| missing `else` | `<fn>/coverage/<n>` |

`MAP.json` is an atto-coverage v1 map. Its sites are sorted by key, and site `i`
is counted by element `i` of the exported array `int64_t atto_cov_counters_v1[]`.
The compiler never overwrites an existing map. The scalar parser keeps no
positions, so every site is at line 0, column 0, which means "unknown".

- Counters are updated atomically and stop at 4,294,967,295. Threads that reach
  the limit together can pass it by at most one each. They never wrap.
- Hits before a checked failure are kept, and the failure status is unchanged.
- Paths that share the code after an `if` share its counters, even though the
  compiler emits that code more than once.
- Each build checks that removing the probes gives back the plain program.
- `emit-object` output does not change.

Imports, `try`, `match`, conditional returns, tuples, structs, text and actors
fail with `E_COVERAGE_UNSUPPORTED`, and nothing is written.

`orescranelift --instrument-capabilities` prints the capability manifest.
Coverage is level L1: the backend has no error or cleanup hooks, which L2 needs.
