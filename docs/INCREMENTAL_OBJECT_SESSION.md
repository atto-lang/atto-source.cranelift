# Bounded host-native object session

The library exposes an explicit process-local whole-source scalar object
session. Its fixed host-native emitter and compiler installation define the
target. It retains a single successful exact source/object pair, subject to
a maximum 4 MiB accounted payload. Retention is optional; an oversized
result still compiles successfully. Failed source or backend compilation
does not replace a successful generation. No caller-provided objects, disk
trust, package graphs, JIT fallback or default CLI changes. This is not
function-granular checked IR reuse or a general compiler correctness proof.
