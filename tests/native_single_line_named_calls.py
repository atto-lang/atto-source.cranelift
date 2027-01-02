"""Compare native outputs against the single-line call registry in atto-platform-conformance."""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--registry", type=Path, required=True,
                        help="atto-platform-conformance/conformance/single-line-named-calls-v1.json")
    parser.add_argument("--backend", choices=("llvm", "cranelift"), required=True)
    parser.add_argument("--compiler", type=Path, required=True)
    args = parser.parse_args()
    registry = json.loads(args.registry.read_text())
    assert registry["schema"] == "atto.single-line-named-calls-v1"
    with tempfile.TemporaryDirectory() as directory:
        # Reuse the same path so any source filename embedded in IR agrees.
        source = Path(directory).resolve() / "guest.atto"
        ir = source.with_suffix(".ll")
        llvm = args.backend == "llvm"
        command = ([args.compiler, "--emit-nominal-llvm-v1", source, "-o", ir] if llvm
                   else [args.compiler, "emit-hosted-nominal-object-v1", source])

        def emit(case_id, program, reject=False):
            ir.unlink(missing_ok=True)
            source.write_text(program)
            result = subprocess.run(command, capture_output=True, timeout=60)
            if reject:
                assert result.returncode > 0 and result.stderr, (case_id, result)
                assert not ir.exists() and not result.stdout, case_id
                return None
            assert result.returncode == 0, (case_id, result.stderr)
            artifact = ir.read_bytes() if llvm else result.stdout
            assert artifact, case_id
            return artifact

        accepted = rejected = 0
        for case in registry["cases"]:
            if case["expected"]["kind"] == "return-i64":
                actual = emit(case["id"], case["source"])
                assert actual == emit(case["id"], case["control"]), case["id"]
                accepted += 1
            else:
                assert case["expected"]["artifact"] is False
                emit(case["id"], case["source"], reject=True)
                rejected += 1
        assert accepted and rejected
        print(f"{args.backend}: {accepted} identical artifacts, {rejected} rejections without output")


if __name__ == "__main__":
    main()
