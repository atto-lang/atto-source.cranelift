# Actor trace lifecycle finite differential model

The shared Python validator is copied byte-for-byte from the matching Java/LLVM checker (Git blob `02a42b5781947b87af0ee868aab177031d48d41a`). This test compares its actual accept/reject result against independent partial-order constraints for all permutations of three finite histories: ordinary delivery, CONTROL fencing and discard, and a write-locked receive. It also checks six negative witnesses for stale generation, wrong message, duplicate settlement, CONTROL priority, lock release, and retirement.

Run `python3 tests/actor_trace_lifecycle_model.py` and the same with `-O`. There are 46,080 permutations per run. This is not a model of all runtime interleavings, physical quiescence, compiler instrumentation completeness, or a proof of native actor correctness. The checker only validates supplied observed histories.
