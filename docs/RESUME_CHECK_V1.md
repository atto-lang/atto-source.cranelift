# The resume check

Status: in force for every step function of the nominal native compiler: `main`,
tasks, actor receives, serve lanes and pipe stages. Error code:
`E_RESUME_CHECK`.

An `await` compiles to a state machine, as in Rust. The step function of a
task, a receive or `main` asks the runtime for something. If the answer is
"parked", the step returns. Later the runtime calls it again with the number of
that resume point. By then the registers and the native stack are gone. Only
the frame is left.

A mistake here compiles well and runs well, until an answer arrives late. So
the compiler does not trust its own lowering. It reads the finished CLIF of
every step function and refuses the program if one of the rules below does not
hold (`src/nominal_resume_check.rs`).

## The claim

> If a step function is accepted, then it does not matter which requests park.
> Every pattern of "ready" and "parked" gives the same calls to the runtime, in
> the same order, with the same values, as if every answer had been ready.

## The rules

1. Each resume number enters its own block. Every other number fails.
2. No register and no stack slot is used after a resume unless this entry
   defined it.
3. Every frame slot that is read was written on every path that leads to the
   read, also through a suspension. A path that a test of a frame word rules
   out does not count: behind `finally`, the code tests how the body ended, and
   a path that last set that word to another number cannot be taken. An unclear
   write in between ends this knowledge.
4. No variable is used that this entry neither assigned nor restored.
5. After the runtime accepted a suspension, the step returns without touching
   the frame. Another thread may already run it.
6. Only an accepted suspension reports one, and it always does.
7. A cancelled entry goes to the cancel edge of its own resume point.
8. A ready answer and a resume meet in one block, with the same registers. Each
   is the restored copy of what was saved for it directly before this request.
   No stack slot is read there from before, unless both ways left the same
   number in it.

## Why they imply the claim

Take one request, and compare the run where it is ready with the run where it
parks. Both are the same up to the request.

- The parked run changes nothing that it can see later: it returns without
  touching the frame (5), and reports the suspension (6).
- It is entered again with the number of this request, and goes to the block of
  this request and to no other (1).
- Code on the way there only restores (8). The two runs are now in the same
  block. Their frames are equal. Their registers are equal: each was saved
  directly before the request and comes from the same slot (8).
- From here on both run the same code. It can only tell them apart by something
  that is not equal: a register or stack slot of the earlier entry (excluded by
  2 and 8), or a variable or slot that was never written (3 and 4).

So one request can be changed from "parked" to "ready" without a visible
difference. Doing this for the requests one after the other gives the claim for
every pattern. A cancelled entry is the same argument with rule 7.

## What is assumed

- **The runtime keeps its side.** It gives the same frame back, unchanged. It
  enters a step once for each suspension, on one thread at a time. The result
  of a request is the same whether it was ready at once or later. The loan
  rules for suspension are checked before this, by the borrow checker.
- **The frame starts as the lowering says.** The runtime hands it out zeroed;
  only the words listed in `RootLayout::checked` rely on that. For a pipe stage
  and for a task with values, a prepare callback starts the array context
  before the first entry (`ARRAY_CONTEXT_START`).
- **The code before the dispatcher gives the same values in every entry**: the
  address of the frame, and whether an actor runs it. The stack limit is the
  exception. It belongs to the thread, so every entry asks for it again and it
  must never be saved in the frame. The check does not look for that.
- **A callee that gets an address in the frame writes only behind it**, not in
  front of it.
- **The list of requests is complete.** The lowering reports each request. A
  resume point without one is refused.
- The step from CLIF to the finished program is correct: Cranelift's code
  generation here, `src/nominal_llvm_ir.rs` and LLVM in atto-source.llvm. Both
  compilers have the same check, tests and document.

## What is not covered

- `rt cooperate` and timers in a receive always park. There is no ready run to
  compare with. The check proves that whatever comes back was saved for this
  request, but not that it comes back into the same variable. The tests below
  do cover that.
- Recursion copies whole frames, with slots that have no value yet. Such a word
  may be moved or ignored, not used.
- Handles in the frame can name memory that the runtime owns. Whether that
  memory still lives is the business of the region and loan checks.
- This is an argument on paper about a small checker, not a machine-checked
  proof. The tests are there because of that.

## How the check is tested

`src/nominal_resume_check_test.rs` runs the finished CLIF and plays the
runtime. Each entry starts with new registers and with garbage on the stack.

- **Every small program, every answer.** 4,548 programs over output, waiting,
  branches, loops, `break`, `return`, `throw!`, `try`, `try` values,
  `finally`, `defer` and a helper call. Up to six requests, all patterns of answers are tried. With
  more, each single one, all, none and both alternations. Programs with cleanup
  are also cancelled at every request. The output must be what the source means,
  which the test computes from the syntax alone. 105,747 runs.
- **Broken code.** 20,295 variants of step functions, each with one change: a
  call or store left out, another number, another register, a branch turned
  round. Whatever the check still accepts must behave the same under every
  answer. It refuses 4,619, and none of the others depends on the answers.
- **Every fixture.** All programs under `tests/fixtures` that suspend are
  compiled, and the check must not refuse any. It must never stand in the way of
  a correct program.

`cargo test resume_check -- --ignored --nocapture cost` measures the cost. It
grows with the size of the program. When every second statement suspends, the
check is 15 to 19 percent of the compile time. A function that never suspends
is not checked and costs nothing.

## Adding a request

Get a number with `ResumeTable::add`, make the request with that number as its
**last** argument, and report it with `ResumeTable::requested`. If the program is
then refused, the message names the rule's subject: the resume number, the slot
or the register.
