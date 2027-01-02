#!/usr/bin/env python3
"""Compile actual Atto sources and replay native guests with pinned runtime receipts."""
import fcntl
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def git(root, *args):
    return subprocess.check_output(["git", "-C", root, *args], text=True).strip()


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def verified(root, expected):
    if len(expected) != 40 or git(root, "rev-parse", "HEAD") != expected:
        raise RuntimeError(f"unexpected source checkout {root}")
    if git(root, "status", "--porcelain", "--untracked-files=all"):
        raise RuntimeError(f"dirty source checkout {root}")


compiler_root = Path(os.environ["ATTO_CRANELIFT_REPLAY_COMPILER_ROOT"]).resolve(strict=True)
runtime_root = Path(os.environ["ATTO_CRANELIFT_REPLAY_RUNTIME_ROOT"]).resolve(strict=True)
compiler_sha = os.environ["ATTO_CRANELIFT_REPLAY_COMPILER_SHA"]
runtime_sha = os.environ["ATTO_CRANELIFT_REPLAY_RUNTIME_SHA"]
verified(compiler_root, compiler_sha)
verified(runtime_root, runtime_sha)
compiler = Path(os.environ.get("ATTO_CRANELIFT_REPLAY_COMPILER_BINARY",
                               compiler_root / "target/debug/orescranelift")).resolve(strict=True)
sanitize = os.environ.get("ATTO_CRANELIFT_REPLAY_SANITIZE", "0") == "1"
cache_base = Path(os.environ.get("ATTO_CRANELIFT_REPLAY_CACHE",
                                 Path(tempfile.gettempdir()) / "atto-cranelift-native-replay"))
cache = cache_base / f"{compiler_sha}-{runtime_sha}-{'asan' if sanitize else 'O2'}"
cache.mkdir(parents=True, exist_ok=True)
include = runtime_root / "src/main/cpp"
runtime = include / "oreslang/runtime"
clang = os.environ.get("CLANG", "clang")
flags = ["-O1", "-g", "-fsanitize=address,undefined", "-fno-omit-frame-pointer"] if sanitize else ["-O2", "-g"]

args = sys.argv[1:]
separator = args.index("--") if "--" in args else len(args)
guest_args = args[separator + 1:]
args = args[:separator]
check = "--check" in args
build_only = "--build-only" in args
paths = [arg for arg in args if not arg.startswith("--")]
allowed_flags = {"--check", "--build-only", "--platform=server", "--platform=cli", "--allow-net=127.0.0.1:0"}
grant_flags = [arg for arg in args if arg.startswith(("--allow-net-listen=", "--allow-net-connect="))]
read_flags = [arg for arg in args if arg.startswith("--allow-read=")]
if check and build_only or len(paths) != 1 or any(arg.startswith("--") and arg not in allowed_flags and arg not in grant_flags and arg not in read_flags for arg in args):
    sys.exit("usage: replay-cranelift-native.py [--check|--build-only] [--platform=server|cli] [scoped grants] source.atto [-- guest args]")
source = Path(paths[0]).resolve(strict=True)
if check:
    os.execv(compiler, [str(compiler), "check-nominal-source-v1", str(source)])
result = subprocess.run([compiler, "emit-hosted-nominal-object-v1", source], capture_output=True)
if result.returncode:
    sys.stderr.buffer.write(result.stderr)
    sys.exit(result.returncode)
object_sha = hashlib.sha256(result.stdout).hexdigest()
dest = cache / object_sha
dest.mkdir(exist_ok=True)

with (dest / "build.lock").open("w") as lock:
    fcntl.flock(lock, fcntl.LOCK_EX)
    obj = dest / "guest.o"
    obj.write_bytes(result.stdout)
    symbols = subprocess.check_output(["nm", "-g", obj], text=True)
    http_hosted = "oreslang_source_http_main_init" in symbols
    cli_hosted = any(line.split()[-1].lstrip("_") == "oreslang_source_main_init" for line in symbols.splitlines() if line.split())
    if http_hosted and cli_hosted:
        sys.exit("ambiguous native source-runtime entrypoint")
    hosted = http_hosted or cli_hosted
    if hosted:
        executable = dest / ("native-http-server" if http_hosted else "native-cli")
        receipt_path = dest / "build-receipt.json"
        completed = False
        if executable.exists() and receipt_path.exists():
            receipt = json.loads(receipt_path.read_text())
            completed = (receipt["runtime_commit"] == runtime_sha
                         and not receipt["runtime_dirty"]
                         and receipt["compiled_source_object_sha256"] == object_sha
                         and receipt["binary_sha256"] == digest(executable))
        if not completed:
            env = dict(os.environ, SANITIZE="1" if sanitize else "0")
            script = "build-native-source-http.sh" if http_hosted else "build-native-source-cli.sh"
            link = subprocess.run([runtime_root / "scripts" / script, obj, dest],
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env)
            if link.returncode:
                sys.stderr.buffer.write(link.stderr)
                sys.exit(link.returncode)
        carriers = os.environ.get("ATTO_ROOT_CARRIERS", "4")
        if http_hosted:
            if read_flags or guest_args or grant_flags and not any(arg.startswith("--allow-net-listen=") for arg in grant_flags):
                sys.exit("HTTP replay input requires explicit listener authority and no CLI arguments")
            exec_args = [str(executable), "0", "512", carriers, *grant_flags]
        else:
            exec_args = [str(executable), "--carriers", carriers, *read_flags, *grant_flags, "--", *guest_args]
    else:
        if guest_args or grant_flags or read_flags:
            sys.exit("standalone source replay does not accept provider grants or arguments")
        executable = dest / "pure-guest"
        if not executable.exists():
            shared = cache / "pure-runtime"
            shared.mkdir(exist_ok=True)
            with (shared / "build.lock").open("w") as runtime_lock:
                fcntl.flock(runtime_lock, fcntl.LOCK_EX)
                objects = []
                for name in ("NativeRecordRegion", "NativeIntArrayRegion", "NativeStringRegion", "NativeProcessValues", "NativeStringArrayCodec"):
                    compiled = shared / f"{name}.o"
                    if not compiled.exists():
                        temporary = shared / f"{name}.tmp"
                        subprocess.run([clang, *flags, "-std=c11", "-pthread", "-I", include,
                                        "-c", runtime / f"{name}.c", "-o", temporary], check=True)
                        temporary.replace(compiled)
                    objects.append(compiled)
                bridge = shared / "entry.c"
                bridge.write_text("#include <stdint.h>\nextern int32_t oreslang_nominal_entry_v1(int64_t*);\n"
                                  "int main(void){int64_t result=-1;return oreslang_nominal_entry_v1(&result)?111:(int)result;}\n")
                temporary = dest / "pure-guest.tmp"
                subprocess.run([clang, *flags, "-pthread", bridge, obj, *objects, "-o", temporary], check=True)
                temporary.replace(executable)
        exec_args = [str(executable)]
    receipt = {
        "source": str(source), "source_sha256": digest(source),
        "compiler_commit": compiler_sha, "compiler_tree": git(compiler_root, "rev-parse", "HEAD^{tree}"),
        "compiler_binary_sha256": digest(compiler),
        "runtime_commit": runtime_sha, "runtime_tree": git(runtime_root, "rev-parse", "HEAD^{tree}"),
        "guest_object_sha256": object_sha,
        "guest_binary_sha256": digest(executable), "sanitized": sanitize,
        "command": exec_args,
    }
    if hosted:
        receipt["runtime_build_receipt"] = str(receipt_path)
    else:
        receipt["pure_runtime_source_sha256"] = {
            f"{name}.c": digest(runtime / f"{name}.c")
            for name in ("NativeRecordRegion", "NativeIntArrayRegion", "NativeStringRegion", "NativeProcessValues", "NativeStringArrayCodec")
        }
        receipt["clang"] = subprocess.check_output([clang, "--version"], text=True).splitlines()[0]
    (dest / "source-receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
    if not build_only:
        with (cache / "executed-source-objects.jsonl").open("a") as receipts:
            receipts.write(json.dumps(receipt, separators=(",", ":")) + "\n")
if build_only:
    print(executable)
else:
    os.execv(executable, exec_args)
