# Native catalog ABI

Expose choose(year, revision, left, leftScore, right, rightScore) with six
signed i64 inputs and one i64 result using the platform C calling convention.
Compile the two guest functions from atto-platform-conformance #2313.
The test entry point needs an explicit export wrapper because the guest
normally exposes only main. Compare signed scores directly to avoid overflow.
Revision 3 admits IDs 7 and 9 for 2014, ID 8 for 2015. Reject every other
pair. Zero denotes abstention. Prefer the left eligible proposal on ties.

Link the emitted object with oracle.c and run the executable. A passing
reference object is only evidence for that object. Record compiler, guest
and object digests, commands, target and exit status separately for each
backend. The LLVM reference is in atto-source.llvm #2458.
