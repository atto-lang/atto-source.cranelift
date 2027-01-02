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

## Nominal programs

`orescranelift emit-coverage-nominal-object-v1 SOURCE.atto UNIT MAP.json > OBJECT`
does the same for `emit-hosted-nominal-object-v1`: one file with classes, actors,
enums, `Option`, `Result`, arrays, text, loops, `guard` and `match`. The entry
point is that of the ordinary object, and the counters, their limit and the map
are as above. The map target ends in `-nominal-object`.

- Methods are `<Class>.<name>/<arity>`; the arity leaves out `self`.
- An actor's handler is `<Actor>.receive/1`. Its members and the hooks `init`,
  `on_start` and `tear_down` are `<Actor>.<name>/<arity>`. All instances of an
  actor share the counters, and the hits of a turn that failed or was restarted
  stay.
- Sites have the line and column that atto-source.rs reports.
- The arms of a returned `match` are statements. Other `match` arms have no site
  of their own; the statements in them do.
- Each build also compiles the program without its counters and requires the
  bytes of the ordinary object.

These fail with `E_COVERAGE_UNSUPPORTED`: imports, modules and namespaces; tasks
and channels; `try`, `trap`, `defer` and `recover`; `match` inside a larger
expression; generic declarations; and `mtd` methods outside a class. The last two
have no agreed site key yet.

## Objects for debugging

`orescranelift emit-debug-nominal-object-v1 SOURCE.atto UNIT MAP.json > OBJECT`
compiles the same nominal programs for atto-debugger. Nothing is counted.
Instead, each spawn, send and broadcast of a general actor first calls
`atto_source_mail_site_v1(SITES, ROW)`, which the native runtime of
atto-source.llvm stores with the event (its `docs/ACTOR_EVENTS_V1.md`). And each
statement that fails calls `atto_source_mail_fault_v1(SITES, ROW, REASON)` on its
way out: for `throw!`, `raise!`, `panic!`, an overflow, a division by zero, a
shift count or an index out of range, and as "other" for everything else. The
runtime keeps the first call of a turn, so the event of an actor that failed in a
function names the statement in that function. Code that does not fail runs no
call.

- `MAP.json` is a map as above with one site for each statement, and `ROW` is its
  position. The statement of a call inside an argument
  or a member is the one that contains it.
- `SITES` points to 32 bytes that name the list: the SHA-256 of
  `atto-actor-sites-v1`, the SHA-256 of the source in hexadecimal, and for each
  row `semantic_id`, line and column separated by tabs. Every part ends in a
  line feed. A reader can thus tell whether a map fits a recording.
- The object only links with a runtime that was built with
  `ATTO_ACTOR_EVENTS=1`, from a commit that has both functions.
- Programs without a spawn or send fail with `E_DEBUG_UNSUPPORTED`, and the
  others as for coverage.

`orescranelift --instrument-capabilities` prints the capability manifest.
Coverage is level L1: the backend has no error or cleanup hooks, which L2 needs.
So is the debugger: spawns, sends and failures of actors name their statement, but
receives, restarts and ends do not. There are no events for a `throw!` or
`raise!` in `main`, and none for suspend or resume.
