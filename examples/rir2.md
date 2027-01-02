# RIR2 native object experiment

Build with the locked Cranelift dependencies. Run on Linux x86-64 with GNU
binutils, cc and Python 3 for the differential suite.

```sh
cargo build --locked --example rir2
python3 examples/test_rir2.py target/debug/examples/rir2
printf 'RIR2 64 02\na0001\nx0001\n' | target/debug/examples/rir2 > counter.o
```

Consume the object only on exit zero. Link it for the build host CPU.
The C ABI exports void rir2_forward(uint64_t *) and void rir2_inverse(uint64_t *).
Each call requires exclusive access to exactly the declared number of
initialized, naturally aligned, zero-extended unsigned 64-bit slots.
The caller checks these conditions before entering the kernel. The returned
tuple replaces the slots in place. The operand width governs arithmetic.
The complete tuple is needed for recovery.

The compiler validates the input before lowering, loads slots into SSA values,
and stores final values only after the whole region. It uses Cranelift's
object backend. This standalone experiment does not add source syntax,
connect the production CLI or qualify mailbox dispatch.
