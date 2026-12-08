#!/usr/bin/env python3
"""Canonical negative admission through actual Cranelift CLI, not GPU execution."""
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
BLOB = "067d557ac02b85a9f1ea44811bf106a1529926de"


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def main():
    require(len(sys.argv) == 2, "expected compiler path")
    compiler = Path(sys.argv[1]).resolve(strict=True)
    data = (ROOT / "contracts/v2/cpu-gpu-task-unsupported-v2.json").read_bytes()
    require(hashlib.sha1(b"blob " + str(len(data)).encode() + b"\0" + data).hexdigest() == BLOB,
            "canonical corpus drift")
    cases = json.loads(data)
    require(len(cases) == 10, "expected ten cases")
    # Separate direct task expressions from canonical typed-let cases: the
    # latter can stop at an earlier, independently verified binding gate.
    direct = {
        "direct-task": "pub fnc main():int{return task { 42 };}",
        "direct-cpu-task": "pub fnc main():int{return cpu task { 42 };}",
        "direct-gpu-task": "pub fnc main():int{return gpu task { 42 };}",
        "direct-nb": "pub fnc main():int{return nb { 42 };}",
        "direct-nb-cpu": "pub fnc main():int{return nb cpu { 42 };}",
        "direct-nb-gpu": "pub fnc main():int{return nb gpu { 42 };}",
        "direct-empty-gpu-task": "pub fnc main():int{do gpu task {}; return 42;}",
    }
    failures = []
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        src = folder / "main.atto"
        def invoke(mode):
            return subprocess.run([str(compiler), mode, str(src)], cwd=folder,
                                  capture_output=True, timeout=30)
        src.write_text("pub fnc main():int{return 42;} // gpu cpu nb", encoding="utf-8")
        for mode in ("run", "ir", "emit-object"):
            positive = invoke(mode)
            require(positive.returncode == 0 and bool(positive.stdout),
                    f"{mode} scalar control failed: {positive.stderr!r}")
            if mode == "run":
                require(positive.stdout.strip() == b"42", "wrong scalar result")
            for name, source in {**cases, **direct}.items():
                try:
                    src.write_text(source, encoding="utf-8")
                    result = invoke(mode)
                    require(result.returncode == 1 and not result.stdout and bool(result.stderr),
                            f"{mode}/{name}: expected nonzero diagnostic, zero output; got {result.returncode}")
                    require(list(folder.iterdir()) == [src], f"{mode}/{name}: unexpected artifact")
                    diagnostic = result.stderr.decode("utf-8", errors="strict")
                    if name in direct or name in {"cpu-sync-value", "gpu-sync-value", "gpu-cpu-gpu-nested"}:
                        require("EXECUTION_DOMAIN_UNSUPPORTED" in diagnostic, diagnostic)
                        stage = "DOMAIN"
                    elif "E_LET_UNSUPPORTED" in diagnostic:
                        require("let Future<int>" in source, diagnostic)
                        stage = "EARLIER_BINDING"
                    elif name == "empty-gpu-task-reject":
                        require("unexpected token" in diagnostic and "void" in source, diagnostic)
                        stage = "EARLIER_ENTRY_SIGNATURE"
                    else:
                        require(any(code in diagnostic for code in (
                            "EXECUTION_DOMAIN_UNSUPPORTED", "E_UNSUPPORTED_TYPE", "SUSPENSION_UNSUPPORTED",
                            "suspension_unsupported", "execution_domain_unsupported",
                        )), diagnostic)
                        stage = "DOMAIN_OR_TYPE"
                    print(f"CRANELIFT_GPU_V2_REJECT|{mode}|{name}|{stage}|{diagnostic.strip()}")
                except (RuntimeError, UnicodeError, subprocess.TimeoutExpired) as exc:
                    failures.append((mode, name, str(exc)))
                    print(f"CRANELIFT_GPU_V2_FAIL|{mode}|{name}|{exc}", flush=True)
            src.write_text("pub fnc main():int{return 42;} // gpu cpu nb", encoding="utf-8")
    require(not failures, f"{len(failures)} cases failed precise admission checks: {failures!r}")
    print("CRANELIFT_GPU_V2_PASS cases=10 modes=3 canonical_negatives=30 direct_negatives=18 scalar_controls=3 GPU_GUEST_NOT_EXECUTED")


if __name__ == "__main__":
    main()
