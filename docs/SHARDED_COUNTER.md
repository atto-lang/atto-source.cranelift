# Hosted counter programs

Use the exact selectors `atto.std/sharded_counter` and
`atto.core/counter_math`. The [shared source and contract](https://github.com/atto-lang/atto-common-source/blob/0bd29045bf9d2c2991a7c3ce70371750358e11af/docs/SHARDED_COUNTER.md)
define the Atto API, admission limits and concurrency semantics.
The build verifies the embedded module and frontend bytes. Local guest files
cannot replace either module.

Use `new_u64(width)` or `automatic_u64()` for a `ShardedCounter<u64>`.
Call `counter.add(1u64)` with a typed delta and `value_u64(counter)` to
read the unsigned sum. The [guest test](../fixtures/sharded-counter/u64.atto) covers wraparound
and concurrent updates while shrinking.

On hosts with 64-bit atomics, `run` JIT-compiles separate Cranelift
functions for main, each task, and the embedded Atto library functions.
The host handles checked arithmetic, output, task scheduling and opaque
counter operations. The shared scope joins workers before releasing JIT
memory. `ir` displays the generated CLIF without finalizing executable code.

```sh
cargo run --locked --bin orescranelift -- run fixtures/sharded-counter/tasks.atto
cargo test --locked --test hosted_counter --test library_profile_admission
cargo test --locked --lib sharded_counter
```

The task program prints `0|8042|3.75`. The shared CLI tests also execute
unsigned wraparound, invalid widths, task failures and concurrent resizing.
`check` and `ir` never execute the guest. The bounded hosted profile accepts
a public main and up to 32 CPU tasks, each capturing one immutable handle.
An automatic counter uses one slot per configured worker plus the root.
Set `ATTO_COUNTER_WORKERS` from 1 through 32 before running the process.
The pool size stays fixed within a run. Explicit counter resizing remains
available while workers execute. Read after awaiting all tasks for the final
total. During writes a read can combine samples from different instants.

This profile does not admit general library graphs, tenant execution or
ahead-of-time object emission.
