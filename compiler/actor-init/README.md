# Experimental integer actor initialization

## Backend integration

`ActorGenerationV1::compile_jit` checks startup declarations and immutable projections. The startup hook takes the input once before writing the actor's state through a guard. A scalar JIT expression can use up to four distinct input projections. `ScalarActorV1::spawn_with_init` copies named integer arguments for each child. The shared harness reuses one compiled generation. Linked v1 images reject startup declarations.

`SupervisedScalarV1` retains a private copy for a bounded number of replacements. If a turn overflows, the supervisor initializes a fresh actor and restores its last committed scalar fields. Failed writes and output do not carry over. The supervisor releases its copy after the final replacement.

Run from the checkout root.

```sh
cargo test --locked --test actor_scalar_profile_v1
```

## Initial experimental runner

Generated Rust drives ActorGenerationV1 and ScalarActorV1. This separate harness retires the actor on zero and starts fresh with its original input. It provides no AOT or supervisor certification.

From the repository root, run these commands with Node.js.

```sh
node compiler/actor-init/check.mjs
node compiler/actor-init/compile.mjs compiler/actor-init/snapshot.atto /tmp/worker-output
```

The output must be a new path. This emits intermediate source. Use the parity runner to compile, link and execute it. For restart.atto supply a third path containing a supervisor snapshot such as `{"seed":"40"}`.

The opt-in frontend accepts one schema with 1–256 required int fields, one immutable startup take, a single scalar assignment with up to 64 projections and up to 16 closed spawn sites. The caller supplies integer literals or statically known locals. The String message is unobserved. The second supported shape is the linked counter in restart.atto. No ambient inheritance, general closures, arbitrary handlers or production isolation guarantees. The default compiler entry point is unchanged. Isolated actors are unsupported.

See [the proposed contract](https://github.com/atto-lang/atto-spec/pull/1181) and [shared cases](https://github.com/atto-lang/atto-spec/pull/1182). The matching branch in atto-lang/atto-compilers-parity-testing is `feature/actor-init-int-v1`. Run `python3 actor-init/verify.py --targets cranelift` from that checkout with sibling repositories. The runner checks shared files for drift.
