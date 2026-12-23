# Visibility parity qualification

Tracks #1135, atto-lang/atto-spec#998/#999 and atto-lang/atto-platform-conformance#2357.

Verify AOT object linkage and source identity.

Audit current source and overlapping PRs. Enforce private/default, pub[pkg], pub, explicit export, lexical internal, foreign external, protected and final. Authenticate package identity and intersect enclosing visibility. Test same namespace, sibling namespace, foreign package, forged identity, alias, reexport, generic, reflection, inheritance, FFI and hotload. Reject unsupported constructs without executable artifacts. Preserve full AOT, zero-GC, static/dynamic linkage and dispatch and actor isolation where supported. Require exact-head positive and negative compiled guest evidence. Design only; NOT_EXECUTED. AI: GPT-6.2 Sol.
