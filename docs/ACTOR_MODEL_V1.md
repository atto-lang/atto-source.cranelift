# Models of actor programs, v1

`orescranelift print-actor-model-v1 PROGRAM.atto` prints a small model of the
program's actors. [atto-model-checker](https://github.com/atto-lang/atto-model-checker.rs)
runs every schedule of it and lists each text that the program can print:

```bash
orescranelift print-actor-model-v1 till.atto | atto-model-checker --actors
```

```text
HOLDS in every schedule of this model: 476 states
6 different outputs:
  "cake: 6\nclosing: 6\nlast: closing\nclosed\n"
  "tea #1: 7\ncake: 3\nclosing: 3\nlast: closing\nclosed\n"
  "tea #1: 7\ncake: 6\nclosing: 6\nlast: closing\nclosed\n"
  ...
```

The program is `tests/fixtures/actor-models/till.atto`. The last line shown is a
lost sale: both customers read the same balance before an `await`.

To check a rule, add a line such as `invariant Till.balance >= 0` to the model.
The checker then prints the shortest schedule that breaks it.

## Where it comes from

`src/frontend/nominal_model.rs` and `nominal_model_flow.rs` read the same checked
program from which native code is made. Functions are written out where they are
called. An object is the numbers in it, and an Array is one list for each of them.
A String is a number in a table, and an actor reference is the number of the actor.

## What is modelled

- `receive` of `actor`, `serial actor` and `isolated actor`: state, locals,
  branches, loops, calls, whole numbers with overflow, Bool, Strings, enums,
  objects that do not change, `Option`, `Result`, and Arrays of these
- each `await` commits state and mail, and other receives may run there. The same
  holds for an `await` of the program's own suspending functions
- tasks: results, errors, panics, `cancel_task()`, tasks that a function returns, and
  what happens to tasks that are left when their receive or function ends
- `task scope`, also nested, in a cleanup, and around tasks that are stored in an
  Array: see below
- `throw!`, `try`, `catch`, `trap!`, `defer` and `finally`, also after a cancellation
- actors that are started anywhere, in a loop or by another actor, with `init`,
  `on_start` and a mailbox of a given size
- refused mail: full, stopping and ended
- `stop!`, `get_done()` and `tear_down`. `await spawn` and `get_done()` throw when the actor
  has failed for good, with the text of its last error
- the end of `main`: accepted mail is handled, then actors stop, newest first

### Task scopes

`scopes.atto` in `tests/fixtures/actor-models` shows them:

- The first task that fails cancels the others and stops the body of the block. Its
  cleanup runs, and the block throws what the task had thrown. After a panic of any
  of its tasks nothing can be caught.
- The body stops only at an `await` or where it starts a task. A result that was there
  before the failure comes first, so the body can catch the error of a task it waits for.
- A cleanup that is running ends first. A `try` inside the block does not catch the stop.
- If the body fails by itself, its own error goes on, and the tasks are cancelled.
- The block ends when all its tasks have. Tasks that are stored keep their results.

### Supervision

`broken.atto` and `family.atto` in `tests/fixtures/actor-models` show it. The runtime
supervises each actor:

- After a panic, everything goes back to the last commit, suspended receives are
  dropped and no cleanup runs. After an error, the other receives and the tasks run
  their cleanup first. Then the actor starts again, with its mail.
- More than 3 failures in 10 seconds end the actor. The model has no clock. From the
  fourth failure on it has both: the actor ends, and the actor goes on.
- The cleanup before a restart has a time limit. The model has both here too: the
  cleanup ends in time, or what still waits is dropped.
- A failing `init`, `on_start` or `tear_down` ends the actor.
- When an actor ends, in any way, the actors that it started are told to stop. They
  handle the mail they have, run `tear_down`, and then stop the actors that they
  started. A restart keeps them. Actors that `main` started are independent.

This compiler has no supervisor with a strategy in the source language. `under workers`
has the same rules as above. Supervision trees with strategies have a model of their own
in atto-model-checker (`--supervision`, [atto-model-checker.rs#9](https://github.com/atto-lang/atto-model-checker.rs/pull/9)).

## What is not modelled

These make a result weaker than it looks:

- Time. A sleep is an `await` that can end at any moment after it began. The
  model can therefore show an output that real timers make very unlikely. Its length
  is in the model, but it counts only for the comparison in both directions below.
- Exit codes, signals, standard error, and the size of a mailbox in bytes.
- The order of cleanups. The runtime begins with the newest. The model has every order.

If `main` itself fails, the search stops with "inconclusive".

A program that uses anything else is refused with `E_MODEL` and a reason. The
most frequent reasons are input, recursive functions, objects that change, threads,
`double`, the contents of a String, broadcasts, and actors that implement a protocol.

A search stops at 200,000 states. A line `states 2000000` in the model allows more.

## Does the model match the program?

`scripts/check-actor-models.sh` compiles programs to native code, runs each one
several times on 1, 2, 4 and 10 carriers, and checks that everything printed is
an output of the model. `examples/random_actor_programs.rs` writes random
programs for it.

That can show that the model forbids something that happens. It cannot show that the
model allows too much, because a rare schedule may not occur in the runs.

`scripts/compare-actor-models.sh` looks in both directions. `atto test --race` from
[atto-test.rs](https://github.com/atto-lang/atto-test.rs) runs the compiled program in every
order, one thread at a time, and `atto-model-checker --actors --every` compares all that
it printed with all that the model allows:

- nothing was printed that the model does not allow in any schedule
- the program and the model have the same results if the model makes only the choices of
  that test runtime: whole turns, a virtual clock, and a fixed order within an actor

A result is the set of printed lines, and whether the program then waits forever. To
compare one program:

```bash
atto test --race --compiler orescranelift --runtime atto-source.llvm --printed till.runs till.atto
orescranelift print-actor-model-v1 till.atto | atto-model-checker --actors --every till.runs
```

The limits of this:

- It is a test of the programs that were compared, not a proof.
- What the model allows beyond that test runtime, such as another order of resumption or
  a sleep that ends late, is compared only in the first direction.
- `atto test --race` runs `main` from one wait to the next without a stop. With more than
  one carrier, an actor can also run between two sends of `main`. The model has those
  schedules, and only the runs on several carriers can show them.
- If not every order was tried in time and a result is missing, nothing follows. The
  script then says "inconclusive".
- The fixed order is that of the runtime, not a promise of the language. If a newer
  runtime has another one, `src/actors/tested.rs` in atto-model-checker.rs has to follow.
