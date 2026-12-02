# Bounded host-native whole-object sessions

On Linux x86-64, the opt-in `incremental_object::ObjectSession` and
`incremental_native::SemanticObjectSession` APIs share one implementation.
Both fully parse the current closed source before reuse. The exact session
requires byte-identical source; the semantic session requires full structural
Program equality and rejects trace-bearing programs. Cold builds force native
emission. Failure preserves the previous successful generation.

Source admission is limited to 64 KiB and the existing conservative standalone
profile. The exact session has a configurable 0–4 MiB accounted source/object
budget; the semantic session additionally limits retained object bytes to 2 MiB.
This accounting is not a resident-memory or zero-allocation guarantee: parser
AST limits are independent. The trusted host keeps ISA/toolchain fixed.
No caller objects, disk authority, JIT fallback, or default CLI activation.
For function-level reuse use the existing LinkedObjectSession; for authenticated
persistent reuse use PersistentLinkedSession. Their direct ABI invalidation
and publication policies are unchanged.
