# atto-tenancy

Runs tenant VMs inside a Rust process, on the core that every Atto backend shares (`libtenantvm`, from
`atto-source.llvm`). `verification/tenant-vm-hostile-suite` attacks it, and shows how to build and use it.

Untrusted guests are refused until the Spectre tests and an outside security review have passed. The compiler does
not use this crate yet.
