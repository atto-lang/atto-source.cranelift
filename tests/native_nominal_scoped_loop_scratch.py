#!/usr/bin/env python3
"""Run compiled guests whose stdin read leaves a scratch region open before a scoped loop."""
import argparse
from pathlib import Path
import subprocess
import tempfile

GUESTS = {
    # A read inside a branch, then a channel loop.
    "read-then-loop": ("""
        pub susp fnc main() -> int {
          let int total = 0;
          if true do
            val first = readch stdio.in;
            if first.is_err() do return 3; fi
          fi
          val Channel<int> numbers = Channel<int>.bounded(4);
          writech numbers, 1;
          writech numbers, 3;
          loop {
            val int next = readch numbers;
            set total <- total + next;
            if next == 3 do break; fi
          }
          return total;
        }
    """, 4),
    # Counted loops on either side, with reads again after a scoped loop.
    "read-then-for": ("""
        pub susp fnc main() -> int {
          let int total = 0;
          let int seen = 0;
          for (let int round = 0; round < 3; set round <- round + 1) {
            val first = readch stdio.in;
            if first.is_err() do return 3; fi
            set seen <- seen + 1;
          }
          val Channel<int> numbers = Channel<int>.bounded(4);
          writech numbers, 1;
          writech numbers, 3;
          for (let int i = 0; i < 2; set i <- i + 1) {
            val int next = readch numbers;
            set total <- total + next;
          }
          loop {
            val again = readch stdio.in;
            if again.is_err() do return 5; fi
            set total <- total + 1;
            if total == 6 do break; fi
          }
          return total * 10 + seen;
        }
    """, 63),
}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--backend", required=True, choices=("cranelift", "llvm"))
    parser.add_argument("--cc", default="clang")
    parser.add_argument("--compiler", required=True, type=Path)
    parser.add_argument("--native-builder", required=True, type=Path,
                        help="build-native-source-cli.sh from the pinned native runtime")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as raw:
        work = Path(raw).resolve()
        for name, (source, expected) in GUESTS.items():
            guest, obj, out = work / f"{name}.atto", work / f"{name}.o", work / name
            guest.write_text(source)
            if args.backend == "cranelift":
                command = [args.compiler.resolve(), "emit-hosted-nominal-object-v1", guest]
            else:
                ir = work / f"{name}.ll"
                command = [args.compiler.resolve(), "--emit-nominal-llvm-v1", guest, "-o", ir]
            built = subprocess.run(command, capture_output=True, timeout=60)
            assert built.returncode == 0, (name, built.stderr)
            if args.backend == "cranelift":
                obj.write_bytes(built.stdout)
            else:
                subprocess.run([args.cc, "-O2", "-c", ir, "-o", obj], check=True, timeout=60)
            subprocess.run(["bash", args.native_builder.resolve(), obj, out],
                           check=True, capture_output=True, timeout=300)
            for carriers in (1, 4):
                ran = subprocess.run([out / "native-cli", "--carriers", str(carriers), "--"],
                                     input=b"alpha\nbeta\n", capture_output=True, timeout=30)
                assert ran.returncode == expected and not ran.stderr, (name, carriers, ran)
                print(f"PASS {name} carriers={carriers}")


if __name__ == "__main__":
    main()
