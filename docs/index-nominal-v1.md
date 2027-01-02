# Index facts of nominal programs (v1)

`orescranelift --index-nominal-facts-v1 SOURCE.atto UNIT` prints the
[atto-index facts-v1](https://github.com/atto-lang/atto-index.rs/blob/main/docs/FACTS_V1.md)
of one source file: classes, actors, enums, `Option`, `Result`, arrays, text,
loops, `guard` and `match`. The ordinary checker must accept the program first. No code
is generated.

| Record | Content |
| --- | --- |
| `function` | name, arity, owner, result type and position |
| `binding` | parameters, the mail of `receive` with the type of its payload, `self` in constructors and methods, and every local with the type the checker gave it |
| `ref` | where a parameter or local is read or set |
| `field_ref` | where a field is read or set: through `self`, the state of an actor, or a local whose class is declared in the same file; where a constant is read |
| `flow` | which values a local, a field or the result of the function comes from, and which go into the parameters of a call |
| `guard` | each condition, its text, the guard around it and the earlier arms it rules out |
| `call` | calls of functions, methods, actor members and constructors in the file, as the checker resolved them; `spawn` of an actor and `send` to its `receive`; calls of built-ins; functions that are used as a value |
| `site` | each statement, with the innermost guard around it |

An actor's functions are `<Actor>.receive/1`, `<Actor>.<member>/<arity>` and the
hooks `init`, `on_start` and `tear_down`. A `send` calls `<Actor>.receive/1`
later, in the receiver's own turn. So a path through a `send` is not a call stack.

The keys and positions are those of atto-source.rs, and the ones that
[coverage objects](coverage-object-v1.md) count. So the statements and arms of a
coverage map can be looked up in the index.

A call is `EXACT`, or `MAY` once for each implementation that an interface call can
choose. One that cannot be told apart, such as `a.get() + b.get()` on two classes,
has no record. A call in the subject of a
`match` runs before the match, so it is not under that guard; atto-source.rs puts
it there.

A built-in is named as it is written (`builtin:stdio.println`, `builtin:to_string`,
`builtin:Integer.rem`, `builtin:Ok`), and a method after the type that has it:
`builtin:Array.add`, where atto-source.rs writes the name of the variable. A
function of the library that comes with the compiler is a built-in too, unless it
may change an argument: that call has no record, because the change is not known.
What a built-in returns is `DERIVED_FROM` the names in the call.

A constant of the file is a field without an owner: `field:LIMIT`, or
`field:text.LIMIT` for one of `module text`. What its own value is made of has no
record, because that is in no function.

A function that is not called where it is named, as in `apply(twice, 3)` or
`thread.create(work, 1)`, is a `call` of the kind `value`. It is `MAY`: whoever gets
the value can call it. Which arguments it then gets is not known, and the call
through a local or parameter that holds a function is an
`unresolved-calls-not-exported` gap.

A built-in that changes the object it is called on, such as `xs.add(v)`, sets that
local or field: there is a `ref` or `field_ref` with the access `write`, and a
`flow` from every argument.

The names of an argument and of a condition are in their `reads`. A local that
shadows another has its own record: `f/1#x@1` is the second `x` of `f`.

A flow says `COPIED_FROM`, `MOVED_FROM` or `BORROWED_FROM` when the value is only
a name, `RETURNED_FROM` when it is only a call, and `DERIVED_FROM` otherwise. A
value that is computed comes from every name, field of `self` and call result in
it. The same goes for an argument: in `f(g(x))` the parameter of `f` is
`RETURNED_FROM` `g`, and in `f(g(x) + self.v)` it is `PASSED_DERIVED` from both.
atto-source.rs records only the names in such a value. The
variable of a `for ... of` loop and the names in a `match` arm are derived from the
array and the subject, and the `x` of `defer (|int x| -> ...)(v)` from `v`;
atto-source.rs has no record for that, or for the `e` of `catch (e)`. It also puts the
subject of a `match` under the guard of that match, although it is read before.

**Tasks and suspending calls.** What a `task<T> { ... }` returns goes into the
task, a `Future<T>`, as `DERIVED_FROM`, and never into `#return` of the function
around it. A call of a suspending `f` is `RETURNED_FROM` the result of `f`, with or
without an `await`. If `f` gives a `Future`, the `await` opens it, and that value is
`DERIVED_FROM` the result and the arguments. So is the value of an `await` of a local
from that local.

**Lambdas.** The parameters and locals of a lambda are locals of the function that
it is written in. The value of a lambda is `DERIVED_FROM` the locals from outside
that it reads, because it keeps them. What it is called with and what it returns
is a gap.

**Channels.** `writech c, v` is a write of `c`, and a flow into it from `v`. What
`readch c` gives is `DERIVED_FROM` `c`, and so is the name in an arm of a `select`.

**New objects.** `new C(a, b)` of a class without a constructor is no call. Each
argument is a write of its field and a flow into it. This holds for classes of the
same file, also for error classes. The message of an `Error` is no field.

**Generic declarations** are one function or class, as they are written: `pick/3`
with parameters of type `T`. The type of a local that differs between the copies is
a gap.

A function is `full` when nothing is missing. Otherwise its `gaps` say what is:

| Gap | Not in the facts |
| --- | --- |
| `unresolved-calls-not-exported` | calls without a record, and what goes into them |
| `named-arguments-of-other-files-not-exported` | flows of `name: value` into a function of another file |
| `locals-of-unnamed-types-not-exported` | a local whose type cannot be written, and everything about it |
| `fields-of-other-objects-not-exported` | fields of an object that is not `self`, if its class is not in this file or it is not in a local. The length of a `String`, the size of an array and the message of an `Error` are no fields |
| `writes-into-objects-not-exported` | the flow into a deeper field, as in `a.b.c = v` and `a.b.c.add(v)`, or into a part of an element |
| `constants-and-function-names-not-exported` | reads of a constant of another file |
| `sources-of-caught-errors-not-exported` | what the `e` of `catch (e)` was thrown by |
| `parameters-and-results-of-lambdas-not-exported` | what a lambda is called with, and where its result goes |
| `select arms are not guard-indexed` | that only one arm of a `select` runs |
| `ternary arms are not guard-indexed` | that only one arm of a value `if` or `? :` runs |
| `match arms are guarded by the subject only` | which arm a record is in |

`--index-nominal-facts-v1` reads one closed source. It refuses programs with
imports, namespaces or modules with `E_INDEX_UNSUPPORTED`, as
coverage objects do. The command in the next section accepts them.
`--index-facts-v1` is unchanged: it covers closed `int` and `bool` programs,
without positions.

## With atto-index

`orescranelift --check SOURCE.atto --index NEW_FILE --index-unit UNIT
[--compiler-git-sha SHA]` is how atto-index asks a compiler for facts, so a whole
project can be indexed by the compiler that builds it:

```
atto-index update . --attoc orescranelift
```

The facts are those of `--index-nominal-facts-v1`, and also cover:

- **Imports.** The imported files are read and checked as in an ordinary build.
  Only SOURCE is described. A call into another file names that file:
  `src/math.atto::square/1`. That is the file with the declaration, also through
  `as`, a re-export or an imported namespace. The `unit` record lists every file
  that was loaded in `dependencies`, with its SHA-256, or `null` if it could not
  be read. Files that were only searched for a name in a package are not listed.
  Files of the shared library (`"atto.core/num"`) come with the compiler, so they
  are not listed either, and a call into one is one of a built-in.
- **Files without `main`**, which others import.
- **Modules.** `twice` in `module text` is `text.twice/1`.
- **Statements that have no counter yet**: `rt cooperate`, HTTP servers and streams. A
  source with one of these has functions, parameters and calls, but no `site` and
  `guard` records. Every function then has the gap
  `statements-and-guards-not-exported`, and a call is told apart from others of
  its name in the whole function instead of in its statement.

Locals, references and flows come with the statements: a source without `site`
records has the gap `locals-and-references-not-exported` too.

UNIT must be the end of SOURCE's path. It says where the tree starts in which the
imported files are named. An import from outside of that tree is refused with
`E_INDEX_DEPENDENCY_UNVERIFIED`.

A source without facts, because it is wrong, gives one `unit` record with the
outcome `rejected` and the reason. The exit status is then 1. It is 2 if nothing
was written. `E_INDEX_UNSUPPORTED` is the exception: the compiler accepts that
source, but the index cannot describe it.
