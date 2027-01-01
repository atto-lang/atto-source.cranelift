# Index facts of nominal programs (v1)

`orescranelift --index-nominal-facts-v1 SOURCE.atto UNIT` prints the
[atto-index facts-v1](https://github.com/atto-lang/atto-index.rs/blob/main/docs/FACTS_V1.md)
of one source file: classes, actors, enums, `Option`, `Result`, arrays, text,
loops, `guard` and `match`. The ordinary checker must accept the program first. No code
is generated.

| Record | Content |
| --- | --- |
| `function` | name, arity, owner, result type and position |
| `binding` | parameters, the mail of `receive` with the type of its payload, and `self` in constructors and methods |
| `guard` | each condition, its text, the guard around it and the earlier arms it rules out |
| `call` | calls of functions, methods, actor members and constructors in the file, as the checker resolved them; `spawn` of an actor and `send` to its `receive` |
| `site` | each statement, with the innermost guard around it |

An actor's functions are `<Actor>.receive/1`, `<Actor>.<member>/<arity>` and the
hooks `init`, `on_start` and `tear_down`. A `send` calls `<Actor>.receive/1`
later, in the receiver's own turn. So a path through a `send` is not a call stack.

The keys and positions are those of atto-source.rs, and the ones that
[coverage objects](coverage-object-v1.md) count. So the statements and arms of a
coverage map can be looked up in the index.

A call is `EXACT`, or `MAY` once for each implementation that an interface call can
choose. A call of a builtin has no record. Neither has one that cannot be told
apart, such as `a.get() + b.get()` on two classes. A call in the subject of a
`match` runs before the match, so it is not under that guard; atto-source.rs puts
it there.

Every function is `partial`. Its `gaps` say what is missing: local bindings and
references, calls without a record, and the names that an argument or a guard
reads. The arms of a `match` are guarded by its subject only.

`--index-nominal-facts-v1` reads one closed source. It refuses programs with
`try`, `trap!`, tasks, channels, imports, namespaces, modules, generic
declarations or a `match` inside an expression with `E_INDEX_UNSUPPORTED`, as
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
  are not listed either, and a call into one is a
  `builtin-or-unresolved-calls-not-exported` gap.
  A call into the compiler's own library has no record.
- **Files without `main`**, which others import.
- **Modules.** `twice` in `module text` is `text.twice/1`.
- **Statements that have no counter yet**: `try`, `trap!`, `defer`, tasks,
  channels, lambdas, generic declarations, methods outside their class, and
  `match` in an expression. A source with one of these has functions, parameters
  and calls, but no `site` and `guard` records. Every function then has the gap
  `statements-and-guards-not-exported`, and a call is told apart from others of
  its name in the whole function instead of in its statement.

UNIT must be the end of SOURCE's path. It says where the tree starts in which the
imported files are named. An import from outside of that tree is refused with
`E_INDEX_DEPENDENCY_UNVERIFIED`.

A source without facts, because it is wrong, gives one `unit` record with the
outcome `rejected` and the reason. The exit status is then 1. It is 2 if nothing
was written. `E_INDEX_UNSUPPORTED` is the exception: the compiler accepts that
source, but the index cannot describe it.
