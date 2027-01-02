# HTTP actor v1 admission boundary

Three byte-identical canonical fixtures from atto-platform-conformance
contracts/http-actor-concurrency-lifecycle-v1.json are included in
tests/fixtures/http-actor-v1. The first two are positive declaration cases
on a backend with actual HTTP actor lowering. On the current scalar Cranelift
backend all three must fail closed; no silent scalar fallback or native HTTP
claim is permitted. The 3x4 case additionally requires explicit nonserial
rejection once the serial actor declaration is implemented.

Host inventory: node --test tests/http-actor-fixture-pins.test.mjs
Compiler-negative gate: cargo test --locked --test http_actor_unsupported_gate

The inventory is not compiler execution. A compiler-negative result is not
native HTTP execution or full parity. Replace the negative expectation for
the 1x1 cases only when real transport actor lowering is implemented and
validated against the common lifecycle contract.

## Hosted native HTTP receive turns

`orescranelift emit-hosted-http-actor-object-v1 <source.atto>` emits a
Cranelift native object using the hosted source-actor ABI. The entry source
must declare a shared or isolated actor (`define isolated actor` is the
canonical isolated declaration) receiving `ActorMail<String>`. Its receive
turn claims the HTTP token, may read a body, set headers and update checked
integer actor fields, and awaits a response. It may also request terminal
retirement. A response can be forwarded through a declared module that
exports the typed mutable `HttpExchange` loan and returns `Future<void>`.
The package resolver checks module exports and namespace identity before
lowering the call.

The emitted object exports initialization, receive-turn code, and execution
domain, terminal, and heap-slot metadata. It is linked with the native HTTP
transport and actor scheduler runtime. The callable guest functions use the
scheduler's carrier threads through the runtime adapter. The runtime owns
exchange authentication, frame cleanup, response publication and transport
readiness. Signed arithmetic in guest state updates uses checked native
operations.

This entry point presently accepts a bounded source profile. Its source
checks require one authenticated exchange and one awaited response. General
actor/module bodies, additional actor concurrency profiles, application
supervisor assembly and arbitrary HTTP response construction require further
compiler support. The scalar entry points retain their admission tests above.

The typed unary role is admitted using `define unary http actor Name
receives HttpRequest sends HttpResponse`. Its `receive(ActorMail<HttpRequest>
mail)` returns exactly one `HttpResponse` through `http.response(...)`. The
compiler emits the runtime's authenticated unary claim and return calls and
`http_unary=1` metadata. Ordinary actors advertise `http_unary=0` and
retain their existing exchange claim and respond ABI. The transport stages
the unary response until the native receive frame successfully completes.
The initial typed unary profile supports a literal response or an awaited
request body, and exposes only immutable request method and target text.
