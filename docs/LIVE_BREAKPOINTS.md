# Live breakpoints

`emit-breakpoint-nominal-object-v1` compiles a program that a debugger can stop at any
statement **while it runs**. The program is not restarted, recompiled or patched, and
it contains no JIT. The debugger is [atto-debugger.rs](https://github.com/atto-lang/atto-debugger.rs),
the same one that atto-source.llvm uses.

```sh
orescranelift emit-breakpoint-nominal-object-v1 shop.atto shop.atto > guest.o
ld -r guest.o libatto_debug_native.a -o shop.o
atto-source.llvm/scripts/build-native-source-cli.sh shop.o out
ATTO_DEBUG=auto ATTO_DEBUG_BREAK=1 out/native-cli &
atto-debug attach pid:$! -c 'break shop.atto:12 where subtotal > 5000' -c 'sleep 5' -c stops
```

`cargo build --release -p atto-debug-native` in atto-debugger.rs builds
`libatto_debug_native.a`. The second argument of the command is the path of the source
from the root of the project, which is its name in the debugger. Without `ATTO_DEBUG`
the agent does nothing. An object with breakpoints does not link without an agent.

The command takes the programs of `emit-coverage-nominal-object-v1`
([coverage-object-v1.md](coverage-object-v1.md)) and refuses the same ones, and HTTP servers. As there,
each build also proves that the program without its breakpoints is byte for byte the
ordinary object. Ordinary objects contain nothing of this. In a program of several
files each has its own lines, named from the root of the project:
`break src/lib/price.atto:12`. Libraries of the compiler have none.

## How it works

Before each statement the program reads one byte and takes a branch if it is set. The
agent in the process sets it to arm the line. An armed line copies its variables to the
stack and calls the agent, which may hold the thread.

| Symbol | Purpose |
| --- | --- |
| `__atto_dbg_armed` | One byte for each site |
| `__atto_dbg_image_v1` | The table of sites: function, file, line and variables of each, and the SHA-256 of the source |
| `__atto_dbg_top` | The innermost frame of each thread. A frame names its function and the statement it is at |
| `__atto_dbg_start_v1` | Imported. Gets the table once, before any code of the program |
| `__atto_dbg_fire_v1` | Imported. Called by an armed line |

The layouts are those of `runtime/debug_probes_v1.h` in atto-source.llvm. The value of a
text is the address of its address and its length, both on the stack, or 0 if there is
none. A stop makes no text or object in the program's memory. The table of a program that
lists text has version 2, which needs an agent of atto-debugger.rs that knows text
([PR 46](https://github.com/atto-lang/atto-debugger.rs/pull/46)). An older one says that it
does not support the version, and the program runs without it.

A function that waits returns to the scheduler and goes on in a new call, perhaps on
another thread. It then puts its frames on the list again. Waiting functions that are
called with `await` run inside the code of their caller and still have a frame of their own.

## Limits

- `int`, `bool` and text variables, and such fields of the objects in them, as
  `order.total`. Private fields too. At most 64 for each line, first the variables.
  Others are not listed, rather than shown wrongly: lists, options, objects inside
  objects, and the state of an actor.
- Inside a `task` and a function value, only the variables that it took along are listed.
- A generic function has one site for all of its copies. It lists the variables that
  have the same type in every copy.
- Values are copies. A debugger cannot change the program.
- A waiting function that calls itself is one frame, whatever its depth, and the
  functions between two of its calls are not listed. That also holds for a waiting
  function value that calls another one.
- A `task` and a function value are named after the function they are written in.
- A line with only a `catch`, a `match` pattern or a brace is not a statement. A
  breakpoint on such a line never stops.
- Each call needs more stack, so very deep recursion ends earlier. This matters most for
  a thread with a small `stack_size` on Linux, where the runtime itself takes some 170 KiB
  of it: of a stack of 256 KiB, about 20 KiB are left for calls. There, 400 calls of a
  function of one line fit without breakpoints and not with them. Give such a thread 512 KiB.

## Cost of a build with nothing armed

Processor time on an Apple silicon Mac, the median of five runs each, against the
ordinary object. The machine was busy with other work.

| Program | Ordinary | With breakpoints |
| --- | --- | --- |
| A loop of 400 million rounds of arithmetic | 2.08 s | 2.01 s |
| Prime numbers up to 1.5 million, a call and a short loop for each | 0.23 s | 0.28 s |
| `fib(40)`, which is nothing but calls of a tiny function | 0.73 s | 1.74 s |

So a statement costs next to nothing and a call about 3 ns, for the list of frames.
