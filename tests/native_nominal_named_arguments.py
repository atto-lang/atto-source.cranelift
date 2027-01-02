#!/usr/bin/env python3
"""Compile and execute lexical named-argument order on either native backend."""
import argparse
from pathlib import Path
import subprocess
import tempfile

BOX = "define class Box as pub let int value = 21; end\n"
POSITIVES = {
    "named-effect-order": """
        define class Counter as pub let int value = 0; end
        fnc step(mut Counter counter, int digit): int {
            set counter.value <- counter.value * 10 + digit;
            return counter.value;
        }
        fnc combine(int first, int second): int { return first * 2 + second; }
        pub fnc main(): int {
            val c = new Counter();
            return combine(second: step(borrow! c, 2), first = step(borrow! c, 0));
        }
    """,
    "named-independent-owner": BOX + """
        fnc inspect(rebind Box first, Box second): int {
            return first.value + second.value;
        }
        pub fnc main(): int {
            val first = new Box();
            val second = new Box();
            return inspect(second: second, first: take! first);
        }
    """,
}
# Exercise the same checked binding and evaluation plan without delimiters.
POSITIVES["line-effect-order"] = POSITIVES["named-effect-order"].replace(
    "combine(second: step(borrow! c, 2), first = step(borrow! c, 0));",
    "combine second: step(borrow! c, 2) first=step(borrow! c, 0)",
)
for name, call in {
    "line-explicit": 'connect host: "api.com" port: 443',
    "line-equals": 'connect host="api.com" port=443',
    "line-mixed": 'connect :host port: 443',
    "line-puns": 'connect :port :host',
}.items():
    POSITIVES[name] = f"""
        fnc connect(string host, int port): int {{ return port - 401; }}
        pub fnc main(): int {{
            val host = "api.com"; val port = 443;
            return {call}
        }}
    """
POSITIVES["line-constructor-reordered"] = """
    define class Counter as
        final int offset;
        constructor(int a, int b) { self.offset=a*10+b; }
        pub read(): int { return self.offset; }
    end
    pub fnc main(): int {
        val b=2;
        val c=Counter::new :b a=4
        return c.read();
    }
"""
POSITIVES["line-borrowed-object"] = BOX + """
    fnc inspect(Box first, Box second): int {return first.value + second.value;}
    fnc forward(Box first, Box second): int {return inspect :second :first
    }
    pub fnc main(): int {
        val first=new Box();
        val second=new Box();
        return forward :second :first
    }
"""
POSITIVES["line-default"] = """
    fnc combine(int a? = 4, int b): int {return a*10+b;}
    pub fnc main(): int {val b=2; return combine :b
    }
"""
for name, call in {
    "variable-pun": "f a :b",
    "call-prefix": "f four() b:2",
    "arithmetic-prefix": "f a+1-1 b=2",
    "grouped-nested": "f a: (f a=0 b=4) b=(f a=0 :b)",
}.items():
    POSITIVES[name] = f"""
        fnc four(): int {{return 4;}}
        fnc f(int a,int b):int {{return a*10+b;}}
        pub fnc main():int {{
            val a=4; val b=2; return {call}
        }}
    """
POSITIVES["line-text-bool-defaults"] = """
    fnc connect(string host? = "api.com", int port, bool secure? = true): int {
        if (secure && host == "api.com") { return port; }
        return 0;
    }
    pub fnc main():int {return connect port=42
    }
"""
POSITIVES["line-name-first-defaults"] = POSITIVES["line-text-bool-defaults"].replace(
    "string host?", "host?: string"
).replace("bool secure?", "secure?: bool")
POSITIVES["line-prefix-effect-order"] = POSITIVES["named-effect-order"].replace(
    "combine(second: step(borrow! c, 2), first = step(borrow! c, 0));",
    "combine step(borrow! c, 3) second=step(borrow! c, 6)",
)
NEGATIVES = {
    "named-move-then-read": (BOX + """
        fnc inspect(Box first, rebind Box second): int {
            return first.value + second.value;
        }
        pub fnc main(): int {
            val x = new Box();
            return inspect(second: take! x, first: x);
        }
    """, "E_MOVED"),
    "named-read-then-move": (BOX + """
        fnc inspect(rebind Box first, Box second): int {
            return first.value + second.value;
        }
        pub fnc main(): int {
            val x = new Box();
            return inspect(second: x, first: take! x);
        }
    """, "E_BORROW"),
    "named-explicit-take-to-read": (BOX + """
        fnc inspect(Box first, Box second): int {
            return first.value + second.value;
        }
        pub fnc main(): int {
            val x = new Box();
            return inspect(second: take! x, first: x);
        }
    """, "E_BORROW"),
}
NEGATIVES["line-move-then-read"] = (
    NEGATIVES["named-move-then-read"][0].replace(
        "inspect(second: take! x, first: x);", "inspect second: take! x first=x"
    ), "E_MOVED",
)
NEGATIVES["line-read-then-move"] = (
    NEGATIVES["named-read-then-move"][0].replace(
        "inspect(second: x, first: take! x);", "inspect second: x first=take! x"
    ), "E_BORROW",
)
for name, call, diagnostic in [
    ("unknown", "f a=4 c:2", "E_NAMED_UNKNOWN: unknown named argument c at argument 2"),
    ("duplicate", "f 4 a:2", "E_NAMED_DUPLICATE: duplicate or excessive call argument for a at argument 2"),
    ("missing", "f a:4", "E_NAMED_MISSING: missing call argument b"),
    ("line-order", "f a: 4, 2;", "E_NAMED_ORDER: expected named argument or end of line before comma at argument 2"),
    ("order", "f(a:4,2);", "E_NAMED_ORDER: positional argument follows named argument at argument 2"),
]:
    NEGATIVES[name] = (
        "fnc f(int a,int b):int{return a*10+b;} pub fnc main():int{return " + call + "\n}",
        diagnostic,
    )
for ty, default in [("bool", "42"), ("int", "false"), ("string", "1")]:
    NEGATIVES["invalid-" + ty + "-default"] = (
        f"fnc f({ty} a? = {default}, int b):int{{return b;}} pub fnc main():int{{return f b=42\n}}",
        "E_DEFAULT_LITERAL",
    )
BRIDGE = """#include <stdint.h>
extern int32_t oreslang_nominal_entry_v1(int64_t*);
int main(void) {
    int64_t result = -1;
    return oreslang_nominal_entry_v1(&result) == 0 && result == 42 ? 0 : 1;
}
"""


def run(*args):
    return subprocess.run(args, capture_output=True, timeout=60)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--backend", required=True, choices=("cranelift", "llvm"))
    parser.add_argument("--compiler", required=True, type=Path)
    parser.add_argument("--runtime", required=True, type=Path, help="oreslang/runtime C source directory")
    parser.add_argument("--cc", default="clang")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="atto-native-named-args-") as directory:
        work = Path(directory).resolve()
        bridge = work / "bridge.c"
        bridge.write_text(BRIDGE)
        # Compile the shared runtime once at each optimization level.
        runtime = args.runtime.resolve()
        linked = {}
        for optimization in ("-O0", "-O2"):
            directory = work / optimization[1:]
            directory.mkdir()
            subprocess.run([args.cc, optimization, "-pthread", "-I", runtime.parent.parent,
                            "-c", bridge, runtime / "NativeRecordRegion.c",
                            runtime / "NativeIntArrayRegion.c", runtime / "NativeStringRegion.c"],
                           cwd=directory, check=True, timeout=60)
            linked[optimization] = list(directory.glob("*.o"))
        cases = {name: (source, None) for name, source in POSITIVES.items()} | NEGATIVES
        for name, (source, diagnostic) in cases.items():
            path = work / f"{name}.atto"
            path.write_text(source)
            obj = work / f"{name}.o"
            ir = work / f"{name}.ll"
            if args.backend == "cranelift":
                check = run(args.compiler, "check-nominal-source-v1", path)
                emit = run(args.compiler, "emit-hosted-nominal-object-v1", path)
                if emit.returncode == 0:
                    obj.write_bytes(emit.stdout)
            else:
                check = run(args.compiler, "--check-nominal-source-v1", path)
                emit = run(args.compiler, "--emit-nominal-llvm-v1", path, "-o", ir)
            if diagnostic:
                assert check.returncode and diagnostic.encode() in check.stderr, (name, check)
                assert emit.returncode and diagnostic.encode() in emit.stderr, (name, emit)
                assert not obj.exists() and not ir.exists() and not emit.stdout, (name, emit)
                continue
            assert check.returncode == 0 and emit.returncode == 0, (name, check, emit)
            artifact = ir if args.backend == "llvm" else obj
            assert artifact.stat().st_size > 0
            for optimization, runtime_objects in linked.items():
                binary = work / f"{name}-{optimization[2:]}"
                subprocess.run([args.cc, optimization, "-pthread", artifact, *runtime_objects,
                                "-o", binary], check=True, timeout=60)
                guest = run(binary)
                assert guest.returncode == 0 and not guest.stdout and not guest.stderr, (name, guest)
    print(f"{args.backend}: {len(POSITIVES)} actual native named-call guests at O0/O2, "
          f"{len(NEGATIVES)} diagnostic rejections before emission")


if __name__ == "__main__":
    main()
