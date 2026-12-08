# Parametric concurrent STOP ranking (abstract)

For any finite N >= 1 callers and M >= 1 ordered queues, let each queue have positive capacity, total K. All callers have started STOP. Cursor c_i ranges from 0 to M (receipt fence) and M+1 (returned). Each has own nonnegative receipt debt d_i. Any occupied queue k implies every cursor is <= k. Returned callers have no own debt. No new admissions or prechecks. Atomic removals, claims, settlements, completion, cursor advances, return and carrier exits are the only modeled actions.

Define Q as total queued, D as total debt, R running, F finished, T retired, W live carriers, P prechecks, V=sum_i(M+1-c_i), and B=N(M+1). Then A=Q+D+R+F+T, R+P<=W<=C. All sums are exact mathematical integers, not machine-width arithmetic.

## Lifting the solver obligations

The SMT model uses arbitrary selected and observer caller indices a,b and queue indices l,k, with alias and distinct-coordinate constraints. Every enabled step changes at most one caller and one queue; the observer receives the same delta iff its index aliases the selected index. The pointwise invariant for every caller/queue pair therefore follows by universal instantiation over the arbitrary observer indices, plus the selected/observer cross pairs. Exact aggregate sums are preserved by finite-sum point-update identities; the SMT checks projected conservation and all local sum inequalities. B is passed as a linear parameter rather than multiplying symbolic N and M; B=N(M+1) follows by definition and is not a solver-proved nonlinear identity.

The rank J=2Q+R+D+W+P+V is nonnegative. Each transition reduces it by one, except claim by two. At zero, all physical totals and V vanish; V=0 iff every cursor is M+1 since each contribution is nonnegative. No stutter or environment blocking is modeled.

## Constructive progress and tight bound

When Q>0, choose the first occupied queue l and any caller. Its cursor is <=l. If equal it may remove; otherwise its current earlier queue is empty, so advance is enabled. When Q=0 and D>0, a positive debt owner exists by finite-sum positivity and may settle. When Q=D=0 and V>0, some unfinished caller exists: it may advance through its empty current queue or return at the fence. Otherwise a positive rank implies running work, prechecks, or an idle carrier; finish, abandon or exit respectively is enabled. These witness choices justify the separate linear progress obligations. Every such chosen transition is claim-free and costs exactly one rank unit, so induction on J gives an attainable longest complete trace of length J. All complete traces have length at most J. This is not fairness, wall-clock or implementation-level liveness.

Since Q<=min(A,K), R+D+Q<=A, W+P<=2C and V<=B, J<=A+min(A,K)+2C+B. For any valid parameters a maximizing vector is constructed by filling min(A,K) queue slots greedily across the finite capacities, putting remaining A-min(A,K) debt on caller 0, setting all cursors to 0, W=P=C, and R=F=T=0. It is invariant-admitted, not necessarily reachable from a particular runtime startup. The claim-free path attains the bound. No assertion of concrete task identity, linearization, memory ordering, or backend runtime refinement is made.

The independent executable oracle enumerates bounded full cursor/debt/queue vectors and checks the exact longest path by dynamic programming, including heterogeneous queue capacities and negative controls. Its bounded evidence is separate from the symbolic local obligations and the mathematical finite-sum lifting.
