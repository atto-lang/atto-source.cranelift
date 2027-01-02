# Scalar state-machine export

The explicit host mode emits a native Cranelift object with the C ABI symbol
entry. The signature uses one to four signed 64-bit arguments and a
signed 64-bit result. The host checker enforces ownership, typestate and
branch validity before emission. The compiler independently checks slot
bounds, arity, stack shape, version and the 127-operation limit.

Use a trusted local checkout of atto-lang/atto-common-source at
8600b5da1e04c62ebdf82bbeb86e46ad56d4ede6. Never accept the executable
path from a guest. Set COMMON to the absolute checkout path.

```sh
dir="$COMMON/shared/state_machine_v1"
g++ -std=c++20 -Wall -Wextra -Werror "$dir/portable.cpp" -o "$dir/checker"
cargo build --locked --bin attoc-cranelift
python3 -O tests/machine_v1.py "$COMMON" "$dir/checker" target/debug/attoc-cranelift
```

Invoke attoc-cranelift --machine-v1 /absolute/path/to/checker with ASCII
guest source on stdin and redirect stdout to a file. The Linux test
links each export into a shared object, calls it with runtime inputs
and checks negative diagnostics and malformed projections.
This mode does not enable actors, dynamic guest compilation, default
parser support or freestanding cross-compilation.
