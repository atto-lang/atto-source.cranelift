# Models of actor programs, v1

`orescranelift print-actor-model-v1 PROGRAM.atto` prints a small model of the
program's actors. [atto-model-checker](https://github.com/atto-lang/atto-model-checker.rs)
runs every schedule of it and lists each text that the program can print:

```bash
orescranelift print-actor-model-v1 till.atto | atto-model-checker --actors
```

```text
HOLDS in every schedule of this model: 742 states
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

`src/frontend/nominal_model.rs` reads the same checked program from which native
code is made. Functions are written out where they are called. A String from a
message or from state is a number in a table, and an actor reference is the
number of the actor.

## What is modelled

- `receive` of `actor`, `serial actor` and `isolated actor`: state, locals,
  branches, loops, calls, whole numbers with overflow, Bool, Strings and enums
  with fields
- each `await` commits state and mail, and other receives may run there
- a failing receive goes back to the last commit, drops its mail that was not
  sent yet and every suspended receive, and the actor continues
- `stop!`, `get_done()` and `tear_down`
- the end of `main`: accepted mail is handled, then actors stop, newest first

## What is not modelled

These make a result weaker than it looks:

- Time. A sleep is an `await` that can end at any moment after it began. The
  model can therefore show an output that real timers make very unlikely.
- The fourth failure of an actor. The runtime ends an actor after more than 3
  failures in 10 seconds. The checker has no clock, so it stops there with
  "inconclusive".
- Exit codes and standard error.

A program that uses anything else is refused with `E_MODEL` and a reason. The
most frequent reasons are tasks, `defer`, arrays, actors started in a loop or by
another actor, calls of the program's own suspending functions, `Option` and
`Result`, and Strings that are put together and then kept or sent.

## Does the model match the program?

`scripts/check-actor-models.sh` compiles programs to native code, runs each one
several times on 1, 2, 4 and 10 carriers, and checks that everything printed is
an output of the model. `examples/random_actor_programs.rs` writes random
programs for it.

This is a test, not a proof. It can show that the model forbids something that
happens. It cannot show that the model allows too much, because a rare schedule
may not occur in the runs.
