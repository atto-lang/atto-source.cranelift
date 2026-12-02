# Linked partition encoding: structural injectivity argument

Scope: the current `raw` and `partition` functions in
`src/compiler_artifact_store/linked_session.rs`. This is a mathematical
argument about the format, not mechanized compiler refinement.

Assume finite ASTs, distinct one-byte variant tags, canonical boolean/type
bytes, and every count and byte length representable as u32. No claim is
made that arbitrary external ASTs satisfy those assumptions.

Define a partial reader R that reads one value and returns the unconsumed
suffix. A four-byte big-endian count selects exactly the following byte
length or number of elements, as determined by the schema. A string is a
length followed by UTF-8 bytes; compare bytes, without normalization.
Integers consume eight bytes. The tag selects the fixed payload schema.

Induct on finite tree height. Leaf tags have uniquely determined payload
boundaries. For unary, binary and ternary nodes, apply the induction
hypothesis to each child in order. For counted vectors use induction on
the element count, with the tree-height hypothesis for each child.
A call or named actual first consumes its length-framed name, then
recursively consumes its argument list or expression. A tuple pattern
consumes its counted child list, counted label list (each optional label
has its own discriminator and optional length-framed name), and final body.

Thus R(E(t) || s) = (t, s) for every finite well-framed t and arbitrary
suffix s. Equality of two complete encodings implies equality of their
decoded trees. A strict prefix between two complete encodings would
contradict the suffix property. This is an induction argument, not an SMT
proof of the recursive Rust implementation.

The partition schema composes fixed fields, counted lists and raw trees
in a fixed order: visibility, name, parameter labels, parameter types,
return type, local names/initializers, result, and ABI inventory. The
same left-to-right reader argument establishes injectivity over the
structural tuple of fields, including order. Canonical declaration order
and dependency completeness are separate properties.

The current production admission path calls plan before partition.
The source lexer limits source to 16 KiB and tokens to 4096, the parser
bounds expansion/depth, the linked validator bounds functions to 16,
arity to 8, locals to 4, and expression inspection to 4096 nodes.
Generation encoding separately checks at most 16 entries, nonempty keys
up to 256 KiB, nonempty objects up to 1 MiB, and total size up to 4 MiB.
The generation header is 30 magic bytes plus a four-byte count. Each
entry adds eight length-header bytes plus key and object bytes.

These bounds justify generation count narrowing directly. A complete
mechanized proof that every synthesized raw node and name produced by
all parser transformations satisfies the count assumptions is still
required. The bounded production serializer test is complementary
evidence, not a substitute for that proof.
