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
                if emit.returncode == 0:
                    subprocess.run([args.cc, "-c", ir, "-o", obj], check=True, timeout=60)
            if diagnostic:
                assert check.returncode and diagnostic.encode() in check.stderr, (name, check)
                assert emit.returncode and diagnostic.encode() in emit.stderr, (name, emit)
                assert not obj.exists() and not ir.exists() and not emit.stdout, (name, emit)
                continue
            assert check.returncode == 0 and emit.returncode == 0, (name, check, emit)
            assert obj.stat().st_size > 0
            for optimization in ("-O0", "-O2"):
                binary = work / f"{name}-{optimization[2:]}"
                subprocess.run([args.cc, optimization, "-pthread", "-I", args.runtime.parent.parent,
                                bridge, obj, args.runtime / "NativeRecordRegion.c",
                                args.runtime / "NativeIntArrayRegion.c",
                                args.runtime / "NativeStringRegion.c", "-o", binary],
                               check=True, timeout=60)
                guest = run(binary)
                assert guest.returncode == 0 and not guest.stdout and not guest.stderr, (name, guest)
    print(f"{args.backend}: {len(POSITIVES)} actual native named-call guests at O0/O2, "
          f"{len(NEGATIVES)} ownership rejections before emission")


if __name__ == "__main__":
    main()
