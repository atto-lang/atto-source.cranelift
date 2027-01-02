# Hosted nominal source object v1

`orescranelift emit-hosted-nominal-object-v1 source.atto > source.o`
checks a synchronous nominal source graph, then emits position-independent
native functions with Cranelift. An embedding OS wrapper links the object
and calls `int32_t oreslang_nominal_entry_v1(int64_t *out)`. The guest entry
is `pub fnc main(): int` with no arguments. Success writes the result and
returns zero. Failure leaves the result slot untouched and returns nonzero.

The compiler shares the native runtime's `NativeRecordRegion` and optional
`NativeStringRegion` C ABIs. The runtime repository and exact Git tree are
part of the qualification receipt. The compiler emits native application
control flow, methods, constructors and checked scalar expressions. The
runtime owns each invocation's record and string allocations and performs
checked schema/handle access and deterministic release. The String region
is opened with console capability disabled.

Class identities derive from their resolved source unit and declaration.
Typed references preserve nominal identity through module exports, fields,
returns and call arguments. Closed implicit constructors allocate records
with fixed fields and typed constructor values. `share!` of a proven deeply
immutable unique owner consumes that owner and produces `Shared<T>`.
`share!` of an existing shared reference preserves its allocation identity.
`is` compares only equal nominal Shared payload types. Arithmetic and value
equality refuse references. `take!` consumes a local owner, and an explicit
borrow cannot supply an owned field or return. Moving an owner while a
prior argument in the same expression holds its loan fails before emission.

The profile also admits rebindable scalar locals, native checked loops,
mutable nominal methods with exclusive receivers, explicit mutable call loans,
scoped read loans, checked scalar field writes, typed Array construction,
iteration, checked projections, and context-typed Option/Result constructors,
variant tests and unwrap. Array elements retain their nominal payload type;
array allocation and cleanup use the shared checked native array-region ABI.
The invocation owns a bounded table of native array regions and authenticates
logical array indices before dereferencing runtime handles. All allocated arrays
and records retire at synchronous root exit, including failure paths. This is
an invocation-lifetime arena without a tracing collector. Long-lived actor or
server storage needs separate lifetime and ownership retirement lowering.
Arity-distinct method overloads link independently. Ordinary function and method
recursion has a checked native call-depth bound; routine recursion rejects.
A call is also refused when too little of the thread's stack is left. See
[the stack limit](https://github.com/atto-lang/atto-source.llvm/blob/main/docs/native-stack-limit-v1.md).
Synchronous routine stdout writes use checked String region views and direct OS
writes on the current thread. The String region has console capability disabled,
and no secondary output worker is started.
Explicit constructors use complete ordered field initialization before
publishing the record. Static methods resolve through their nominal class
and visibility. Interface declarations and concrete implementation signatures
are checked before lowering owned upcasts; native dynamic calls branch on
an authenticated nominal implementation tag and invoke the compiled method.
Source HTTP mode (check-source-http-graph-v1 and
emit-hosted-nominal-object-v1 with a suspending HTTP main) resolves the
same authenticated package graph and compiles actual supervisor, router,
interface methods, handler registrations, receive bodies, and a frozen
source actor inventory. Runtime-owned root storage preserves checked
persistent nominal allocations across the accept continuation. Actor
awaits save typed live locals in invocation-owned logical slots; response
and body Futures use the checked source HTTP provider. Native actor
entry authenticates the hidden mailbox envelope through its logical frame
before exposing source-visible exchange/request capabilities. Sealed state guards validate declared read/write effects and lower checked
actor-owned scalar and copied UTF-8 fields under the current carrier
turn. Timer awaits preserve invocation-local state across authenticated
scheduler wakes. Private scalar actor member calls lower within the current
receive's continuation, including an explicit cooperative handoff through
the shared scheduler. Source HTTP binary streaming maps bounded native chunks
to checked Array<int> values, with exact byte conversion and live-owner
analysis across physical response waits. Current chunk scratch is bounded
to 64 KiB; the HTTP transport owns the full configured body limit.

Native execution verification uses the actual shared runtime source:
`python3 tests/native_nominal_identity.py --compiler target/debug/orescranelift --runtime <pinned-native-runtime-path> --sanitize`.

The complete external routing library and its actual source guests can be
executed with `python3 tests/native_nominal_router.py --compiler
target/debug/orescranelift --router <pinned-routing-package> --runtime
<pinned-native-runtime-path> --output <receipt-directory> --sanitize`. Each
fixture is compiled to an object and linked with only the shared runtime and
the entry wrapper. Expected stdout is compared byte-for-byte.

The nominal source linker admits the compiler-owned alloc/string module from
atto-common-source revision 5848329e3954efc2d05f255d48926325b22fe1a2.
It uses canonical explicit borrows and executable shared UTF-8 validation.
The checked scalar Array.get_copy/Option.unwrap_or, owned array field
replacement, while loops, and bit operations are emitted from that source.
The actual bounded HTML TextBuffer fixture performs its own byte staging and
ownership transfer before commit.

For a hosted source graph, ordinary tail-output fnc/method bodies are compiled
as preparation of their actual typed output value. Call sites in the root
or receive continuation await the corresponding native stdout/stderr
provider on scheduler carriers. The runtime retains bounded owned lines
across backpressure; no source String handle escapes to the output service.
Root-context multi-output ordinary void methods with terminal local
return are inlined into checked persistent continuation slots, preserving
their source calls and separate stdout/stderr output operations. Standalone synchronous routine output uses the
ordinary native process endpoint.

The process prelude uses native checked monotonic/realtime clock values and
one process-wide String ID namespace shared with actor state.

HttpServer.serve resolves a literal callback name against the typed source
receiver's declared public suspending method with read receiver and consuming
HttpExchange formal. Native step/retire callback descriptors carry no source
address. The root awaits its owned serve Future while the scheduler admits
independent logical callback lanes. Callback compiler storage persists across
parks. Each physically serialized callback segment opens a new compiler array
scratch generation against the authenticated main allocation table and
retires it before parking or final completion; the runtime separately owns
per-lane record and String scratch. Current callback profile admits the
persistent receiver and scalar, String, and HTTP capabilities as lane locals.

Reachable HTTP operations select source supervisor mode even for an
ordinary int-returning main that creates handler capabilities without opening
a listener. Successful source-root int completion publishes its authenticated
process exit code once; ordinary roots with no reachable HTTP operations use
the standalone checked nominal entry.

Homogeneous Copy tuple products use distinct immutable checked record schemas;
dynamic indexing checks the actual index against product extent before
publishing the copied element. The deliberate hot-deploy broken fixture
therefore emits a native object and fails on its real guest bounds operation.

`(a, b)` makes such a tuple, like `tuple(a, b)`, and `val (a, b) = value;`
binds its elements to names. All elements have one type: `int`, `bool` or
`String`.

A parameter is written `int a` or `a: int`, in any callable and in any mix. Both
declare the same parameter and compile to the same object, so two declarations
that differ only in this order are duplicates. `mut` and `rebind` stay in front:
`rebind a: int`.

Any callable may call a `routine`. A routine cannot recurse, suspend or be used
as a value.

`type Name = T;` and `define type Name as T;` give a type a second name. The
two names mean the same type. An alias has no type parameters and can be used
only in the file that declares it.

The standalone hosted HTTP actor verifier also admits canonical sealed
scalar state with declared state.write and a synchronous scoped
critical-write block, alongside its retained historical fixture profile.

The portable Spin replay harness accepts scripts/replay-cranelift-native.py
as its compiler adapter. Build the compiler checkout first, and pass clean
compiler and runtime source revisions using these environment variables.

- ATTO_CRANELIFT_REPLAY_COMPILER_ROOT
- ATTO_CRANELIFT_REPLAY_COMPILER_SHA
- ATTO_CRANELIFT_REPLAY_RUNTIME_ROOT
- ATTO_CRANELIFT_REPLAY_RUNTIME_SHA

ATTO_CRANELIFT_REPLAY_COMPILER_BINARY optionally selects the built executable.
ATTO_CRANELIFT_REPLAY_CACHE chooses an external object and binary receipt
directory. ATTO_CRANELIFT_REPLAY_SANITIZE=1 selects sanitizer linkage and
ATTO_ROOT_CARRIERS controls the hosted source scheduler carrier count. The
adapter compiles every supplied source path with the pinned compiler, resolves
whether the native object exports the standalone nominal entry or hosted
source supervisor, links the corresponding verified runtime source, and writes
source, compiler, object, runtime, and binary hash receipts to its cache.

## Function values

A lambda or the name of a function is a value. It can be a local, a parameter, a
result, a field, an array element, the payload of an `Option`, `Result` or enum, a
type argument, and something that another lambda keeps. Every spelling of a
function type in the spec is accepted: `fnc(A) => R`, `(A) => R`, `(A) -> R`,
`(A). => R`, `|A|. => R` and `Fnc<R, (A)>`.

With `susp` or `suspends` before it, each of them is the type of a function that may
wait, which is another type: an ordinary function is not accepted for it, nor the
other way round (`E_EFFECT`). `susp |x| -> await read(x)` makes such a value, and so
does the name of a `susp fnc`. Write `await f(1)` in a function that may wait
itself. The call borrows the value and its arguments until it ends, so the `await`
stands directly before it. Such a lambda can start tasks.

A call can name the place: `self.on_press(1)` calls the function in the field
`on_press`, and `handlers[i](1)` calls an array element. The place is borrowed until
the call ends. A class cannot have a method and a function field with one name.

A function value has one owner, like an object. Storing one that has a name needs
`take!`, and a function that is only lent cannot be stored or returned.

What a lambda uses from outside is decided where it is written:

| From outside | A lambda written as an argument that is only lent | Any other lambda |
| --- | --- | --- |
| A copyable value that the lambda does not set | Copied in | Copied in |
| A `let` variable with a copyable value that the lambda sets | `E_CAPTURE` | Moves in |
| An object | Borrowed until the call ends | Moves in |
| An object that is only lent to the function | Borrowed until the call ends | `E_CAPTURE` |

A variable that moved in keeps its value between calls. The name cannot be used
outside any more (`E_MOVED`), unless it is set again, which makes another variable.

A function value is one record. Its schema names the compiled body, and its fields
are the captured values. The body reads and sets a variable directly in the record,
so a call that starts during another call sees its changes. A call selects the body
by schema, as an interface call does, so there are no function pointers and no
run-time code. All calls of one suspending type go through one function that makes this choice, so the
rest of the compiler sees an ordinary suspending call.

These limits are checked and give `E_CAPTURE`, `E_BORROW` or `E_FUNCTION_TYPE`:

- The body reads the objects that the lambda keeps. It cannot change them, give
  them away or put another object in their variable. A lambda keeps at most 16
  values.
- A lambda cannot keep a socket, a thread, a future or a row of an
  `InvertedArray`.
- A function value cannot be a member of a union, or be kept in actor state.
  Messages, channels, tasks, threads and futures cannot carry one at any depth.
- A call of a suspending function is awaited where it is written.
- A parameter of a class type inside a function type is a read loan.

Coverage and `--index-nominal-facts-v1` refuse a program with a lambda. `--check
--index` gives its functions and calls, without statements. Passing a named
function is fine.

## Struct fields

A field of a `define struct` is public unless it says otherwise, so another file can
read it and write a literal: `import struct Point from "./shapes.atto";` and
`Point{x: 1, y: 2}`. `private int x;` keeps a field to the struct's own file and
methods, and `pub[pkg]` to its package. Visibility does not make a field writable:
that takes `let int x;`. Class fields without a keyword stay private.

## Extension methods

`pub extension mtd (int self) is_even(): bool { ... }` is a function that is called
like a method: `n.is_even()`. The receiver is `int`, `double`, `bool`, `String`, or a
struct, class or enum of another namespace that has no type parameters. A struct or
class can also be `(mut self: T)`.

A file calls the extensions that it declares and those that it names:
`import extension is_even, clamped as limited from "atto.core/int_methods";`. Another
file of the same folder needs that import as well. `ints.is_even(n)` calls one
through its namespace without an import.

The call finds an extension by the exact type of the receiver and compiles to the
same direct call as `ints.is_even(n)`. A member always wins, so an extension that has
the name of a member the file can use is refused with `E_EXTENSION_SHADOWS_MEMBER`.
An error class cannot be a receiver yet.
