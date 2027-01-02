# Profile objects (v1)

`orescranelift emit-profile-nominal-object-v1 SOURCE.atto UNIT MAP.json > OBJECT`
compiles a nominal program to the object of `emit-hosted-nominal-object-v1`, plus
three counters for each source function:

| Counter | Meaning |
| --- | --- |
| `3 * i` | calls that entered the function |
| `3 * i + 1` | calls that returned normally |
| `3 * i + 2` | calls that ended in a checked failure, a throw or a panic |

The counters are the exported array `int64_t atto_prof_calls_v1[]`. They are
compiled in ahead of time; no JIT is involved. Nothing measures time.

`MAP.json` has the shape of an atto-coverage v1 map, with function sites only.
Row `i` names function `i`, and the rows are sorted by key. Keys and positions are
those of [coverage objects](coverage-object-v1.md), so both tools name the same
functions.

- Functions, class methods, the hooks and members of actors, and functions that wait
  are counted. A call that waits counts once, however often it waits. A lambda and the
  body of a `task` have no row: what they call is counted.
- A call that was cancelled, or had not ended when the counts were read, has entered
  and neither returned nor failed. Cleanup that it runs is counted like other code.
  Without actors or tasks, entered = normal + failed for every function once the
  guest has returned to its host.
- A handler that returned counts as returned, also when a task that it started and
  did not await then fails the message. atto-source.net counts that as a failure.
- Counters are updated atomically and stop at 4,294,967,296. That value means
  "more than fit in 32 bits", which is the saturated flag of
  [CALL_COUNTS_V1](https://github.com/atto-lang/atto-profiler.rs/blob/main/docs/CALL_COUNTS_V1.md).
- A call that the recursion limit refuses does not enter the function. Its caller
  ends in a failure.
- Bodies that the compiler makes itself have no source key and are not counted.
- Programs with more than 512 functions, the limit of one CALL_COUNTS_V1 snapshot,
  fail with `E_PROFILE_UNSUPPORTED`.
- Programs of several files have rows like those of coverage objects: `<unit>::<key>`.
- The accepted programs are those of coverage objects, without the HTTP programs that
  have no native command line. Others fail with `E_COVERAGE_UNSUPPORTED` or
  `E_PROFILE_UNSUPPORTED`, and nothing is written.
- Each build checks that the program without its counters is the ordinary one.
