#!/usr/bin/env python3
"""Run the exact shared scalar tuple corpus through the real compiler."""
import argparse
import hashlib
import json
import pathlib
import subprocess
import tempfile

p = argparse.ArgumentParser()
p.add_argument("--compiler", required=True, type=pathlib.Path)

a = p.parse_args()
compiler = str(a.compiler.resolve(strict=True))
root = pathlib.Path(__file__).resolve().parent
data = (root / "fixtures/net-native-tuple-corpus-v1.json").read_bytes()
assert hashlib.sha1(b"blob " + str(len(data)).encode() + b"\0" + data).hexdigest() == "d9c3aa4bdb6df10b0a97d384fc5a0d9e7ab09aec"
corpus = json.loads(data)
assert corpus["schema"] == "atto.net.scalar-tuple-guest.v1"
assert [len(corpus[k]) for k in ("positive","negative","overflow")] == [13,8,2]
def run(*cmd):
    return subprocess.run(cmd, capture_output=True, timeout=60)
with tempfile.TemporaryDirectory(prefix="atto-shared-tuple-") as tmp:
    d = pathlib.Path(tmp)
    for kind in ("positive", "negative", "overflow"):
        for row in corpus[kind]:
            source = d / (row["id"] + ".atto")
            source.write_bytes(row["source"].encode())
            assert source.read_bytes() == row["source"].encode()
            check = run(compiler, "check", str(source))
            if kind == "negative":
                for mode in ("check", "ir", "run"):
                    result = run(compiler, mode, str(source))
                    assert result.returncode == 1 and not result.stdout and b"E_" in result.stderr, (row["id"], mode, result)
            else:
                assert (check.returncode, check.stdout, check.stderr) == (0,b"",b""), (row["id"], check)
                ir = run(compiler, "ir", str(source))
                assert ir.returncode == 0 and b"linked function main" in ir.stdout and not ir.stderr, (row["id"], ir)
                guest = run(compiler, "run", str(source))
                if kind == "positive":
                    assert (guest.returncode, guest.stdout, guest.stderr) == (0, (str(row["expected"]) + "\n").encode(), b""), (row["id"], guest)
                else:
                    assert guest.returncode == 1 and not guest.stdout and b"i64 arithmetic overflow" in guest.stderr, (row["id"], guest)
            print("SHARED_TUPLE_PASS", kind, row["id"], hashlib.sha256(source.read_bytes()).hexdigest(), flush=True)
print("SHARED_TUPLE_CORPUS_PASS positive=13 negative=8 overflow=2")
