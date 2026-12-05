import ctypes as C
import pathlib
import subprocess

MODEL = pathlib.Path(__file__).with_name("MultiPoolArbitrarySet.smt2")
SOURCE = MODEL.read_text(encoding="utf-8")
EXPECTED_BLOB = "ba3f00b6da2c32a07af89ec0ffe446e5dd4afd78"
actual_blob = subprocess.check_output(
    ["git", "hash-object", str(MODEL)], text=True
).strip()
if actual_blob != EXPECTED_BLOB:
    raise SystemExit(f"model blob mismatch: {actual_blob}")

z3 = C.CDLL("libz3.so.4")
for name, restype, argtypes in [
    ("Z3_mk_config", C.c_void_p, []),
    ("Z3_mk_context", C.c_void_p, [C.c_void_p]),
    ("Z3_del_config", None, [C.c_void_p]),
    ("Z3_del_context", None, [C.c_void_p]),
    ("Z3_eval_smtlib2_string", C.c_char_p, [C.c_void_p, C.c_char_p]),
    ("Z3_get_full_version", C.c_char_p, []),
]:
    fn = getattr(z3, name)
    fn.restype = restype
    fn.argtypes = argtypes

def solve(source: str) -> list[str]:
    config = z3.Z3_mk_config()
    context = z3.Z3_mk_context(config)
    z3.Z3_del_config(config)
    try:
        output = z3.Z3_eval_smtlib2_string(context, source.encode()).decode()
        lines = output.splitlines()
        if any(line not in {"sat", "unsat", "unknown"} for line in lines):
            raise SystemExit(f"unexpected solver output: {output}")
        return lines
    finally:
        z3.Z3_del_context(context)

queries = [line for line in SOURCE.splitlines() if line.startswith("(push)")]
if len(queries) != 15:
    raise SystemExit(f"expected 15 proof queries, got {len(queries)}")

baseline = solve(SOURCE)
if baseline != ["unsat"] * 11 + ["sat"] * 4:
    raise SystemExit(f"bad baseline transcript: {baseline}")
print("ARBITRARY_SET_BASELINE_PASS 11 UNSAT 4 SAT")

preamble = SOURCE[:SOURCE.index("(push)")]
mutations = [
    (
        "empty-selection",
        next(line for line in preamble.splitlines() if line.startswith("(define-fun nonempty")),
        "(define-fun nonempty () Bool true)",
        8,
        '(assert (= N 1))(assert (= k 0))(assert (= cap ((as const (Array Int Int)) 10)))(assert (= used ((as const (Array Int Int)) 0)))(assert (= chosen ((as const (Array Int Bool)) false)))(assert (= amount ((as const (Array Int Int)) 1)))(assert reserve)',
    ),
    (
        "reserve-capacity",
        next(line for line in preamble.splitlines() if line.startswith("(define-fun reserve-ok")),
        "(define-fun reserve-ok () Bool true)",
        10,
        '(assert (= N 1))(assert (= k 0))(assert (= cap ((as const (Array Int Int)) 10)))(assert (= used ((as const (Array Int Int)) 9)))(assert (= chosen ((as const (Array Int Bool)) true)))(assert (= amount ((as const (Array Int Int)) 2)))(assert reserve)',
    ),
    (
        "release-underflow",
        next(line for line in preamble.splitlines() if line.startswith("(define-fun release-ok")),
        "(define-fun release-ok () Bool true)",
        11,
        '(assert (= N 1))(assert (= k 0))(assert (= cap ((as const (Array Int Int)) 10)))(assert (= used ((as const (Array Int Int)) 1)))(assert (= chosen ((as const (Array Int Bool)) true)))(assert (= amount ((as const (Array Int Int)) 2)))(assert (not reserve))',
    ),
    (
        "unselected-update",
        "(and (valid p) (select chosen p) accepted)",
        "(and (valid p) (not (select chosen p)) accepted)",
        4,
        '(assert (= N 2))(assert (= k 0))(assert (= cap ((as const (Array Int Int)) 10)))(assert (= used ((as const (Array Int Int)) 0)))(assert (= chosen (store ((as const (Array Int Bool)) false) 0 true)))(assert (= amount ((as const (Array Int Int)) 1)))(assert reserve)',
    ),
    (
        "negative-amount",
        next(line for line in preamble.splitlines() if line.startswith("(define-fun amounts-valid")),
        "(define-fun amounts-valid () Bool true)",
        9,
        '(assert (= N 1))(assert (= k 0))(assert (= cap ((as const (Array Int Int)) 10)))(assert (= used ((as const (Array Int Int)) 1)))(assert (= chosen ((as const (Array Int Bool)) true)))(assert (= amount ((as const (Array Int Int)) (- 1))))(assert reserve)',
    ),
]
for name, old, new, query_index, inputs in mutations:
    if preamble.count(old) != 1:
        raise SystemExit(f"non-unique mutation target: {name}")
    mutant = preamble.replace(old, new, 1) + inputs + queries[query_index - 1]
    result = solve(mutant)
    if result != ["sat"]:
        raise SystemExit(f"mutation not detected ({name}): {result}")
    print(f"ARBITRARY_SET_MUTANT_DETECTED {name}")

print(f"ARBITRARY_SET_SOLVER_VERSION {z3.Z3_get_full_version().decode()}")
print("ARBITRARY_SET_VERIFICATION_PASS queries=15 mutants=5")
