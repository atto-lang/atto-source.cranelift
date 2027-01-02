#!/usr/bin/env python3
"""Exercise the checked source worker-supervisor ABI via a real replay adapter."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent


def invoke(command, strict="1", quota="1"):
    env = dict(os.environ, ATTO_REQUIRE_EXPLICIT_SUPERVISOR=strict,
               ATTO_WORKERS_MAX_CHILDREN=quota)
    return subprocess.run(command, env=env, capture_output=True, timeout=120)


def build(adapter, source, strict="1"):
    result = invoke([*adapter, "--platform=cli", "--build-only", source], strict)
    assert result.returncode == 0, result.stderr.decode(errors="replace")
    binary = Path(result.stdout.decode().strip())
    assert binary.is_file(), binary
    return binary


def success(binary, carriers, strict="1", quota="1"):
    result = invoke([binary, "--carriers", str(carriers), "--"], strict, quota)
    assert (result.returncode, result.stdout, result.stderr) == (0, b"", b""), result


def denied(binary, carriers, diagnostic):
    result = invoke([binary, "--carriers", str(carriers), "--"])
    assert result.returncode == 1 and not result.stdout, result
    assert diagnostic.encode() in result.stderr, result.stderr


def main(adapter):
    sequential = build(adapter, HERE / "main.atto")
    siblings = build(adapter, HERE / "quota.atto")
    for carriers in (1, 4):
        success(sequential, carriers)
        denied(siblings, carriers, "E_SPAWN_QUOTA")
        success(siblings, carriers, quota="2")
    with tempfile.TemporaryDirectory() as scratch:
        source = Path(scratch).resolve() / "legacy.atto"
        legacy_text = (HERE / "main.atto").read_text(encoding="utf-8")
        source.write_text(legacy_text.replace(" under workers", "")
                          .replace(" with { supervisor = workers; }", ""),
                          encoding="utf-8")
        result = invoke([*adapter, "--platform=cli", "--check", source])
        assert result.returncode != 0 and not result.stdout, result
        assert b"E_SUPERVISOR_REQUIRED" in result.stderr, result.stderr
        legacy = build(adapter, source, strict="0")
        for carriers in (1, 4):
            denied(legacy, carriers, "E_SUPERVISOR_REQUIRED")
            success(legacy, carriers, strict="0")
        for invalid in (
            legacy_text.replace("under workers", "under root", 1),
            legacy_text.replace("under workers", "under workers with { supervisor = workers; }", 1),
            legacy_text.replace("val first =", "val workers = 1; val first =", 1),
        ):
            source.write_text(invalid, encoding="utf-8")
            result = invoke([*adapter, "--platform=cli", "--build-only", source])
            assert result.returncode != 0 and not result.stdout, result
            assert b"E_SUPERVISOR_SELECTION" in result.stderr, result.stderr
    print("NATIVE_WORKER_SUPERVISOR_PASS carriers=1,4")


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit("usage: replay.py adapter [adapter arguments]")
    main(sys.argv[1:])
