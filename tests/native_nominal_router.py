#!/usr/bin/env python3
"""Compile the actual external router corpus to native Cranelift objects and run it."""
import argparse
from pathlib import Path
import subprocess
import os
import sys

HOST = """#include <stdint.h>
extern int32_t oreslang_nominal_entry_v1(int64_t*);
int main(void) {
    int64_t value = -1;
    return oreslang_nominal_entry_v1(&value) == 0 ? (int)value : 1;
}
"""


def run(args):
    compiler = args.compiler.resolve()
    router = args.router.resolve()
    runtime = args.runtime.resolve()
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    flags = ["-fsanitize=address,undefined", "-fno-omit-frame-pointer"] if args.sanitize else []
    env = dict(os.environ)
    if args.sanitize:
        leaks = "0" if sys.platform == "darwin" else "1"
        env["ASAN_OPTIONS"] = f"detect_leaks={leaks}:halt_on_error=1:abort_on_error=1"
        env["UBSAN_OPTIONS"] = "halt_on_error=1:abort_on_error=1"
    host = output / "host.c"
    host.write_text(HOST)
    runtime_objects = []
    for name in ("NativeRecordRegion", "NativeIntArrayRegion", "NativeStringRegion"):
        obj = output / (name + ".o")
        subprocess.run([args.cc, "-O2", "-g", *flags, "-I", runtime.parent.parent, "-pthread", "-c", runtime / (name + ".c"), "-o", obj], check=True, timeout=60)
        runtime_objects.append(obj)
    host_object = output / "host.o"
    subprocess.run([args.cc, "-O2", *flags, "-c", host, "-o", host_object], check=True, timeout=60)
    passed = 0
    failed = []
    test_root = router / "tests"
    fixtures = [(test_root / "router_semantics.atto", test_root / "expected.txt")]
    fixtures.extend((expected.with_suffix(".atto"), expected) for expected in sorted(test_root.glob("guest_*.expected")))
    if len(fixtures) == 1:
        raise RuntimeError("router guest expected-output fixtures are missing")
    for source, expected in fixtures:
        if not source.is_file():
            raise RuntimeError(f"missing source for {expected.name}")
        if not expected.is_file():
            raise RuntimeError(f"missing expected output for {source.name}")
        obj = output / (source.stem + ".o")
        binary = output / source.stem
        compile = subprocess.run([compiler, "emit-hosted-nominal-object-v1", source], capture_output=True, timeout=45)
        (output / (source.stem + ".compile.stderr")).write_bytes(compile.stderr)
        if compile.returncode or not compile.stdout:
            failed.append((source.stem, f"compile exit {compile.returncode}: {compile.stderr.decode(errors='replace').strip().splitlines()[-1:]}"))
            continue
        obj.write_bytes(compile.stdout)
        link = subprocess.run([args.cc, *flags, "-pthread", host_object, obj, *runtime_objects, "-o", binary], capture_output=True, timeout=60)
        if link.returncode:
            failed.append((source.stem, f"link exit {link.returncode}: {link.stderr.decode(errors='replace')}"))
            continue
        guest = subprocess.run([binary], capture_output=True, env=env, timeout=30)
        (output / (source.stem + ".stdout")).write_bytes(guest.stdout)
        (output / (source.stem + ".stderr")).write_bytes(guest.stderr)
        if guest.returncode or guest.stderr or guest.stdout != expected.read_bytes():
            failed.append((source.stem, f"guest exit {guest.returncode}, stdout length {len(guest.stdout)}, stderr {guest.stderr[:400]!r}"))
            continue
        print(f"PASS {source.stem}", flush=True)
        passed += 1
    for name, failure in failed:
        print(f"FAIL {name}: {failure}")
    print(f"{passed}/{len(fixtures)} exact native guest executions")
    return 1 if failed else 0


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--compiler", required=True, type=Path)
    parser.add_argument("--router", required=True, type=Path)
    parser.add_argument("--runtime", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--cc", default="cc")
    parser.add_argument("--sanitize", action="store_true")
    return run(parser.parse_args())


if __name__ == "__main__":
    sys.exit(main())
