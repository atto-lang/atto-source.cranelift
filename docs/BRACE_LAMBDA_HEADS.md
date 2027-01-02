# Brace callbacks in the nominal frontend

A single inferred parameter can omit the pipes. Typed or multiple
parameters use pipes inside the opening brace. Existing outer pipe lambdas
keep their meaning. These forms produce the same function values, captures
and local return instructions.

```atto
for_each users { |User user| ->
  process_user(user);
}

val add = { |int x, int y| -> return x + y; };
val answer = { -> return 42; };
```

A trailing call accepts a string or identifier argument followed by one
callback at a statement, initializer, return or grouped call root. Its
closing brace can terminate the statement. In a named test, the called
function supplies the context.

```atto
test "first" { t ->
  return t.id;
}
```

This needs an in-scope callable such as
`fnc test(String name, (TestContext) => int body): int` and a compatible
context class. Discovery and suite management are separate runner features.
The normal capture and suspension limits apply. Supply a callable type for
a multi-branch body. A straight sequence of local bindings followed by one
value return can infer its result.

## Verify from the repository root

The Cranelift compiler emits a hosted native object with `emit-hosted-nominal-object-v1`. The guest test links it with the C test host.

```sh
cargo test --locked --test brace_lambda_heads --test nominal_function_values
export ATTO_BRACE_FIXTURES="$PWD/../atto-platform-conformance/fixtures/brace-lambda-heads-v1"
cargo test --locked --test brace_lambda_heads -- --ignored --nocapture
```
