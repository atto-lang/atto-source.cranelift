# Budget-aware alloc growth v2 (source candidate)

The backend-owned stdlib/alloc/budget_growth_v2.atto adds a pure policy that returns a proposed capacity or -1. It changes no existing allocator or capacity API. It assumes signed i64 inputs and allocate-copy-commit, with old and new buffers simultaneously charged. No allocation, pointer, owner handle, or authority is created. Caller must separately charge metadata and other live allocations, handle allocation/copy failure atomically, and retire old storage only after quiescence.

The public import candidate atto.alloc/budget_growth_v2 is exercised by tests/fixtures/alloc-budget-growth-v2.atto. The same library and fixture bytes are proposed for Java, LLVM, Cranelift and .NET. Compiler module resolution and actual compiled guest execution are NOT_EXECUTED. No existing reserve policy is replaced.

Provenance: Spin PR #20 at 81ff8bc8c5a3a3603c4959f0942ad37f58c3f447. Branch-form arithmetic checked locally by Z3 4.13.3.0 against the mathematical V2 policy (6 UNSAT counterexample queries, 1 SAT negative witness; proof source Git blob e4e20a33b12d7884028ba60622f6330032c01b76). A separately written host BigInt branch mirror and independent formula agreed on 998816 combinations (len/cap/extra/limit -1..12; budget -1..24), 50141 admissions and 948675 rejections; 16/16 donor vector expectations matched. The host mirror is not an Atto interpreter or compiler refinement proof.

Next: execute the actual library import; verify symbol resolution, checked i64 lowering and exit status, then connect real reserve/append operations. Preserve existing allocator tests. No actual allocator or Spin HTTP parity claim.
