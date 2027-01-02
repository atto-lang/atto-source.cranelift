# Event-sourced durable actors on Cranelift

An event-sourced actor keeps every change as an event on disk, and comes back with the
same state after a crash. It can also send messages that are stored together with the
event, so that neither is lost without the other.

```sh
orescranelift --event-sourced-actor-v1 bank_account.atto -o bank_account.o
```

The object exports `atto_event_sourced_program_v1`, as the output of `atto-llvm` does. The
runtime is the same too: link the object with a host that uses `EventSourcedActorV1.hpp` or
`EventSourcedServiceV1.hpp` of atto-source.llvm. Its
[guide](https://github.com/atto-lang/atto-source.llvm/blob/main/docs/EVENT_SOURCED_ACTORS_V1.md)
describes the language, the replies, effects, and how to run many actors on threads. To keep the
data on several computers, use the storage in
[atto-eventlog.rs](https://github.com/atto-open-infra/atto-eventlog.rs/tree/main/capi).

## In an Atto program

A program can send commands to the actors that it imports, and change several of them in one
commit:

```atto
const result = await transaction.commit("transfer-17", [
  BankAccount.ref_for("alice").command(AccountCommand.Withdraw({ amount: 5 })),
  BankAccount.ref_for("bob").command(AccountCommand.Deposit({ amount: 5 })),
]);
```

It can also read several of them as they are at one moment, if the actor's file says
`define pub record Account`:

```atto
const now = await transaction.read([BankAccount.ref_for("alice").state(), BankAccount.ref_for("bob").state()]);
```

The compiler puts the actors into the object of the program, and the runtime of
atto-source.llvm runs both:

```sh
orescranelift emit-hosted-nominal-object-v1 program.atto > program.o
path/to/atto-source.llvm/scripts/build-native-source-cli.sh program.o out
out/native-cli --journal bank.db
```

The guide describes the results, several files, and journals on several computers. If a program
dies during a transfer between two files, another program that uses them finishes it. An object
with counters for test coverage cannot have these actors so far.

## Moving between compilers

The files follow atto-spec, `architecture/event-sourced-storage-v2.md`. An actor can be
compiled with Cranelift today and with LLVM tomorrow, and each continues the other's file.

A saved state is used only by the compiler that wrote it. After a change of compiler, the
first start reads all events again, so it takes longer.

## The shared reader

`src/event_sourced_reader` holds the code that reads and checks these actors. It is copied
from atto-source.llvm, at the commit in its `SOURCE` file. Both compilers accept the same
programs and store the same type text because of this. To change it:

1. Change `frontend/src/event_sourced.rs` in atto-source.llvm.
2. Check out the commit that has the change, and run
   `scripts/copy-event-sourced-reader.sh path/to/atto-source.llvm`.

CI fails if a copy was edited here. The same commit provides the runtime and the tests.

## Tests

`tests/event_sourced_actor_v1.test.mjs` compiles more than 100 actors with both compilers,
gives them the same random values, and compares every result. It also lets owners from both
take turns on one file. The workflow `event-sourced-actors.yml` runs the tests of
atto-source.llvm on objects from this compiler too, with killed processes and power cuts, and
its tests of whole Atto programs.

## Limits

- The object is for the computer that compiles it. There is no cross-compilation.
- The output file must not exist yet.
- A source path that goes through a symbolic link is refused. On macOS, `/tmp` and `/var` are
  such links, so use `/private/tmp`.
