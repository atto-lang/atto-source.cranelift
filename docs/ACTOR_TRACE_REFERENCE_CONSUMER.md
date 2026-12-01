# Actor trace reference consumer (Cranelift)

This is a pinned offline reference consumer of the canonical shared v2 contract and lifecycle model from common-source commit ecbcf9f824c872d25017ccf9f6727a4a031e6381. It does not add a Cranelift producer identity to the closed v2 enumeration, change compiler/runtime behavior, or qualify native/guest instrumentation. Do not relabel Cranelift traces as another backend. Any producer extension requires a coordinated versioned schema/checker migration and independent exact-build evidence.
