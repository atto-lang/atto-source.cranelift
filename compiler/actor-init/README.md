# Experimental integer actor initialization

## Backend integration

ActorGenerationV1 checks startup declarations and immutable projections. ScalarActorV1 accepts runtime named arguments through spawn_with_init. The shared harness now reuses a compiled generation. Eight actor tests passed. The scalar JIT accepts four distinct input projections per expression. Caller syntax and AOT remain open.

Run from the checkout root.

```sh
cargo test --locked --test actor_scalar_profile_v1
```

## Initial experimental runner

Generated Rust drives ActorGenerationV1 and ScalarActorV1. The local JIT experiment explicitly retires the actor on zero. It provides no AOT or supervisor certification.

From the repository root, run these commands with Node.js.

```sh
node compiler/actor-init/check.mjs
node compiler/actor-init/compile.mjs compiler/actor-init/snapshot.atto /tmp/worker-output
```

The output must be a new path. This emits intermediate source. Use the parity runner to compile, link and execute it. For restart.atto supply a third path containing a supervisor snapshot such as `{"seed":"40"}`.

The opt-in frontend accepts one schema with 1–256 required int fields, one immutable startup take, a single scalar assignment with up to 64 projections and up to 16 closed spawn sites. The caller supplies integer literals or statically known locals. The String message is unobserved. The second supported shape is the linked counter in restart.atto. No ambient inheritance, general closures, arbitrary handlers or production isolation guarantees. The default compiler entry point is unchanged. Isolated actors are unsupported.

See [the proposed contract](https://github.com/atto-lang/atto-spec/pull/1181) and [shared cases](https://github.com/atto-lang/atto-spec/pull/1182). The matching branch in atto-lang/atto-compilers-parity-testing is `feature/actor-init-int-v1`. Run `python3 actor-init/verify.py --targets cranelift` from that checkout with sibling repositories. The runner checks shared files for drift.
