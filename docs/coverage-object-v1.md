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
does the same for `emit-hosted-nominal-object-v1`: a program with classes, actors,
enums, `Option`, `Result`, arrays, text, loops, `guard` and `match`. The entry
point is that of the ordinary object, and the counters, their limit and the map
are as above. The map target ends in `-nominal-object`.

- Methods are `<Class>.<name>/<arity>`; the arity leaves out `self`.
- An actor's handler is `<Actor>.receive/1`. Its members and the hooks `init`,
  `on_start` and `tear_down` are `<Actor>.<name>/<arity>`. All instances of an
  actor share the counters, and the hits of a turn that failed or was restarted
  stay.
- Sites have the line and column that atto-source.rs reports.
- The arms of a `match` that is used as a value are statements. The arms of a
  `match` statement have no site of their own; the statements in them do. As in
  atto-source.rs, `val x = match ...` counts three times: the declaration, the
  match, and giving its value to `x`.
- A method outside its class has the key of the class: `C.more/1` for
  `mtd (C self) more(int n)`.
- A `catch` counts as `error` each time it is entered, and the block of a
  `finally` or `defer` as `cleanup` each time it runs. Their sites are at the
  `try` or `defer`, as in atto-source.rs. When a `try` has more than one
  `catch`, each is at its own.
- The statements in `task<T> { ... }` belong to the function that starts the task,
  numbered in the order of the source. They count each time a task reaches them.
  atto-source.rs refuses tasks, so these keys have no counterpart there yet.
- So do the statements in a lambda: they count each time the lambda is called. In
  `|x| -> x + 1` the value after the arrow is a statement. atto-source.rs gives a
  lambda a name of its own that changes when other code does.
- The arms of a `select` have no site of their own.
- A generic function or class is one declaration, with the key that it has without
  its type parameters: `pick/3` for `fnc pick<T>(...)`. The hits of all its copies
  are added up, and one that is never used has none. atto-source.rs names each copy
  (`__atto_generic_0_int/3`), and those names change when other code does.
- Each build also compiles the program without its counters and requires the
  bytes of the ordinary object.

### Programs of several files

`SOURCE.atto` is the file with `main`. Every file of the project that it imports,
directly or not, has its own sites, also those that are only read because they are in
its namespace:

- A site is `<unit>::<key>`, with the unit of its own file. `UNIT` names the source
  from the root of the project, as for `--index-unit`, and the other files are named
  from the same root. A file outside of it fails with
  `E_COVERAGE_DEPENDENCY_UNVERIFIED`.
- Keys and positions are those of the index of each file, so a map fits the index that
  `atto-index update` makes of the project.
- The map is sorted by `<unit>::<key>`. Functions of two files can have one name.
- Modules are part of the key: `m.one/1`.
- Libraries of the compiler, such as `atto.std`, have no sites.
- `source_tree` of the map is the digest of the source when that is the only file.
  For more files it is the SHA-256 of what `sha256sum` prints for all of them, sorted
  by unit: `sha256sum src/lib/util.atto src/main.atto | sha256sum`.

Event-sourced actors are refused, and so is `recover` (`E_COVERAGE_UNSUPPORTED`).

## Objects for debugging

This is about the events of actors. To stop a running program at a line, see
[LIVE_BREAKPOINTS.md](LIVE_BREAKPOINTS.md).

`orescranelift emit-debug-nominal-object-v1 SOURCE.atto UNIT MAP.json > OBJECT`
compiles the same nominal programs for atto-debugger, but only of one file
(`E_DEBUG_UNSUPPORTED`). Nothing is counted.
Instead, each spawn, send and broadcast of a general actor first calls
`atto_source_mail_site_v1(SITES, ROW)`, which the native runtime of
atto-source.llvm stores with the event (its `docs/ACTOR_EVENTS_V1.md`). And each
statement that fails calls `atto_source_mail_fault_v1(SITES, ROW, REASON)` on its
way out: for `throw!`, `raise!`, `panic!`, an overflow, a division by zero, a
shift count or an index out of range, and as "other" for everything else. The
runtime keeps the first call of a turn, so the event of an actor that failed in a
function names the statement in that function. Code that does not fail runs no
call.

A `catch`, and a `trap!` that turns a failure into a value, first call
`atto_source_mail_caught_v1(SITES, ROW)`, with the statement of the `try` or the
`trap!`. The runtime records where the failure began and where the program went on,
and forgets it. A `catch` of another type calls nothing. Only an object of a source
with one of these words refers to this function.

An `await` that has to wait calls `atto_source_mail_wait_v1(SITES, ROW)` right before
the code returns to the runtime, so the events for the start and the end of the wait
name its statement. An `await` whose result is there already calls nothing, and
neither does output. Only an object of a source with `await` refers to this function.

- `MAP.json` is a map as above with one site for each statement, and `ROW` is its
  position. The statement of a call inside an argument
  or a member is the one that contains it.
- `SITES` points to 32 bytes that name the list: the SHA-256 of
  `atto-actor-sites-v1`, the SHA-256 of the source in hexadecimal, and for each
  row `semantic_id`, line and column separated by tabs. Every part ends in a
  line feed. A reader can thus tell whether a map fits a recording.
- The object only links with a runtime that was built with
  `ATTO_ACTOR_EVENTS=1`, from a commit that has the functions it calls.
- Programs without a spawn or send fail with `E_DEBUG_UNSUPPORTED`, and the
  others as for coverage.

`orescranelift --instrument-capabilities` prints the capability manifest.
Coverage is level L1: the backend has no error or cleanup hooks, which L2 needs.
So is the debugger: spawns, sends and failures of actors name their statement, but
receives, restarts and ends do not. Going on after a failure, waiting and going on
after a wait name theirs too. There are no events for a `throw!` or `raise!` in
`main`, and none for the waits of a task. When an awaited task fails, the failure
names the `await`, with the reason `other`.
