# Supervised integer actor AOT probe

This opt-in frontend accepts up to eight named stateless actor types with one integer addition receive each and one ordered main routine. It checks identifiers, literals, arithmetic bounds and lifecycle operations. Both supervisor spellings select the only registered host supervisor, workers. An omitted, repeated or unknown owner fails before output. See the paired fixtures for the complete supported grammar.

The lowerer emits a typed input, delta and mode, a scalar Atto receive function and LLVM IR. A fixed native host specializes this lifecycle at build time and links the selected receive implementation. At runtime it supervises one to eight siblings, stores each message in the receiving actor’s private slab, uses the broker for admission and cleanup, flushes the reply and verifies stale grant rejection. The ready and done awaits are synchronous fast paths. No guest parser, interpreter or fallback runs in the executable.

In `siblings.atto` the main routine starts both children, waits for readiness and copies the first integer reply into the second mailbox. Every child has its own grant and heap. The supervisor owns the actor references. No actor contains another actor. The profile checks each binding, the order of the sends and awaits, and arithmetic at every stage. Eight is a probe resource limit only. Stages run in dependency order. Their types may differ. The host test also retires a sender between delivery and consumption to verify that the receiver owns its copy.

In `mixed.atto`, the declarations appear in reverse order. The supervisor starts concurrent Start first and serial Finish second. Each worker receives its own mode and increment at spawn. The two replies are 31 and 42. When increments vary, the checked scalar object receives the worker increment as its second argument. Only one receive kernel is required. The serial counter remains a separate single-child profile. Mixing stateful and stateless declarations is rejected.

Run the optional shared checks with `ACTOR_BACKEND=rust sh "$CONF/fixtures/supervised-actor-v1/mixed.sh" "$PWD/actor-aot/run.sh"` or select the other backends below.

From the repository root run one of the following in a trusted checkout with Rust 2024 support.

```sh
sh actor-aot/test.sh
USE_LLVM17=1 sh actor-aot/test.sh
cargo build --locked --bin orescranelift
ATTO_COMPILER="$PWD/target/debug/orescranelift" sh actor-aot/test.sh
```

Default uses Rust native addition. The second path needs Linux x86-64, cc and libLLVM-17 and compiles the receive function with the LLVM C API. The third invokes `orescranelift emit-actor-bundle-v1 source.atto fresh-directory` on the original supervised source. The compiler parses the closed profile once, validates the generated scalar function through the ordinary frontend, and emits receive.o and entry.rs for the host linker. Only consume a fresh directory after successful exit. A failed selected emitter stops the build. Use only trusted links and sources. These probes have no untrusted execution support.

The checks require exact output and event order for two supervisor syntaxes and a changed-input control. They separately exercise cancellation of a parked receive, stale wake rejection, foreign handle rejection and progress of a replacement. This does not prove simultaneous turns, guest suspension, distributed supervision, full Atto actor support or sandboxing. The ordinary run and check modes remain unchanged.

The shared suite lives in atto-platform-conformance under `fixtures/supervised-actor-v1`. Run from this compiler checkout with CONF pointing to the conformance checkout.

```sh
ACTOR_BACKEND=rust sh "$CONF/fixtures/supervised-actor-v1/check.sh" "$PWD/actor-aot/run.sh"
ACTOR_BACKEND=llvm17 sh "$CONF/fixtures/supervised-actor-v1/check.sh" "$PWD/actor-aot/run.sh"
ACTOR_BACKEND=cranelift ATTO_COMPILER="$PWD/target/debug/orescranelift" sh "$CONF/fixtures/supervised-actor-v1/check.sh" "$PWD/actor-aot/run.sh"
```

The linked program reads `ATTO_WORKERS_MAX_CHILDREN` at startup. The default
is eight children. A single ASCII digit from 1 through 8 sets a smaller or
equal limit. Invalid values produce `E_SPAWN_POLICY`. If the entire chain
cannot fit, the root exits with status 1 and `E_SPAWN_QUOTA` before starting
any child. This cap applies to one closed group and counts children only.

## Serial counter extension

The opt-in counter form executes 1–64 ordered rounds on one serial child.
The broker holds separate mailbox and state handles. A scoped write loan
passes the prior scalar and payload to the checked two-input Cranelift
object and writes back the result before ending the loan. Each round
flushes one reply. A failed write retires the child without reporting done.
Use the same adapter with fixtures/supervised-counter-v1/check.sh.
The standalone LLVM probe now uses a two-input ABI for every profile.
The serial counter still runs synchronously.

## Spawning and supervision

An actor may spawn another actor under an explicit supervisor. Spawning establishes a new actor identity with a private heap and mailbox. The spawning actor can retain an actor reference. It does not contain the new actor or gain access to its heap. This profile currently lowers spawns in main only.

## Independent sibling receives

In `independent.atto` both sends occur before either await. The trusted host admits both turns, copies each integer out of its mailbox, releases the loans and runs the receives on two scoped execution paths. One uses the calling thread and one uses a scoped worker. Only integer values and increments cross the thread boundary. The supervisor joins both handlers before releasing either admission and publishes replies in source order. Each actor still has its own admission policy. A serial actor can run alongside a different actor.

The two replies are 31 and 18. The shared adapter checks the output and lifecycle events. The host test independently verifies overlapping handlers with a barrier and distinct thread IDs. A separate failure test checks retirement after a handler panic. Reply-dependent chains remain sequential. This bounded host path does not use the production scheduler and does not qualify untrusted execution.
