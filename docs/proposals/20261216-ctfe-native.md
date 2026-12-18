# CTFE and native layout

Tracks #1123. Proposed implementation contract, NOT_EXECUTED.

Evaluate deterministic pure operations under explicit fuel and memory limits; reject forbidden effects and diagnose exhaustion. Canonical target integer widths, packed layouts, alignment, endianness, C ABI and specialization. Compare compile-time and runtime results and cross-target receipts.

Coordinate https://github.com/atto-lang/atto-spec/pull/883, https://github.com/atto-lang/atto-spec/pull/885 and https://github.com/atto-lang/atto-spec/pull/886 plus earlier #866–869 in atto-spec. Audit existing implementation before changing it. Require executable positive/negative tests and exact-head receipts. No implementation claim.
