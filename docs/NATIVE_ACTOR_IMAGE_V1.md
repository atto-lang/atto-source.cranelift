# Native actor image v1

Compiles one scalar actor to the native code image that
[atto-source.llvm](https://github.com/atto-lang/atto-source.llvm/blob/main/docs/ATTO_ACTOR_HOT_DEPLOY_V1.md)
emits and loads. A host built on the LLVM actor runtime can link the object as
its running image, or load it as a module and hot-swap a live actor to it. It
does not matter which of the two compilers built the other image.

```sh
orescranelift emit-native-actor-image-v1 counter.atto counter.o counter.manifest
cc -shared counter.o -o counter.so   # macOS: add -undefined dynamic_lookup
```

The command creates new files or nothing. It never overwrites.

The manifest is optional. An image holds only hashes of its names, and the
manifest gives the real field names, initial values and protocol strings. It is
the same file, byte for byte, as LLVM's `--actor-state-manifest`, so
`oreslang-llvmc --upgrade-from` reads it too.

## What the object exports

| Symbol | Meaning |
| --- | --- |
| `atto_actor_<T>_abi_v1` | 8 native-endian `u64`: magic `ATTOACT1`, version 1, field count, state schema ID, DATA protocol ID, flags, CONTROL contract ID, heap slot capacity |
| `atto_actor_<T>_fields_v1` | field count, then five words per field: name ID, type (0 = int), mutable, has a constant, the constant |
| `atto_actor_<T>_traits_v1` | its size in bytes (16), then 1 if the source has `self.send`, else 0. A host may ignore it |
| `atto_actor_<T>_migrations_v1` | only if the source has `upgrade from` or `downgrade to` blocks: a count and a pointer to the entries. Each entry holds a direction, the other version's fields and a pure function |
| `oreslang_actor_<T>_init(heap, domain, epoch)` | runs once per incarnation, before the first message |
| `oreslang_actor_<T>_on_message(heap, domain, epoch, message)` | runs one message, and returns the value passed to `self.send`, or 0 |

IDs are FNV-1a-64 of strings that every backend shares. They detect
incompatibility. They do not authenticate an image.

The object imports the runtime's field, frame and panic calls, so it only loads
into a host that defines them. The host owns the actor's state.

## Interface files

```sh
orescranelift emit-native-actor-interface-v1 counter.atto counter.attoabi counter.attoi
```

`.attoabi` (profile `atto-actor-image-int-v1`) describes the compiled image for
a host: symbols, compatibility IDs, state slots in heap order and migration
headers. `.attoi` (format `atto-actor-interface-int-v1`) describes the actor
for a sender or an upgrade: what it receives and replies, its state, and the
versions it upgrades from and downgrades to. An actor has these files exactly
when it has an image. LLVM's `--actor-abi` and `--actor-interface` write the
same bytes;
[its document](https://github.com/atto-lang/atto-source.llvm/blob/main/docs/ATTO_ACTOR_HOT_DEPLOY_V1.md)
explains each value.

The files under `tests/fixtures/native-actor-interface` are the same in both
repositories. Change them together.

## Rules

- A turn computes every value before it writes any. If its arithmetic
  overflows or divides by zero, it writes nothing and reports a panic. The host
  then retires that incarnation.
- If the host refuses a call, the turn ends there and returns 0.
- A migration block that fails its arithmetic writes nothing, and the actor
  keeps its old state and code.
- `on_start` runs before the fields are initialized, so a panic in it leaves
  none of them set.

## What is refused

| Source | Reason |
| --- | --- |
| a field with no literal that `on_start` does not assign | a supervisor restart runs this image's own `init` |
| `on_start` reading a field before it has a value | same |
| anything outside the scalar actor profile | see `src/actor_scalar_profile_v1.rs`: 1 to 3 int fields and `receive(ActorMail<int>)` |

This is a separate format from `emit_image`, whose manifest only this
repository's own host understands.

## Tests

`cargo test --test native_actor_image_v1` links images with a small stand-in
host and refuses each host call in turn.

`scripts/test-native-actor-image-llvm-host.sh` needs a built atto-source.llvm.
It compares the exported words of both compilers, then runs LLVM's unmodified
hot-deploy and migration test hosts for all four pairings of running image and
upgrade: canary, promote, supervisor restart, rollback, derived migrations and
written migration blocks, under ASan and UBSan.

`.github/workflows/native-actor-image-cross-compiler.yml` builds both compilers
and runs that script, then atto-polyglot-actors' `scripts/test-native-images.sh`
with the same two compilers. It pins the other two repositories to exact
commits. To try newer ones, start it by hand with `llvm_ref` or `polyglot_ref`.

Executed on macOS arm64 against atto-source.llvm `9ce61ffca`, and on Linux
x86-64 (emulated on an arm64 Mac) against `530f8fe4a`.
