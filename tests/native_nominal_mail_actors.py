#!/usr/bin/env python3
"""Compile, link and run the general actor programs in tests/fixtures/mail-actors-v1.

Rejected programs must fail in the compiler. The runtime comes from the
atto-source.llvm checkout that holds --native-builder."""
import argparse
import concurrent.futures
import os
from pathlib import Path
import subprocess
import tempfile

PROGRAMS = Path(__file__).resolve().parent / "fixtures/mail-actors-v1"
LONG = "abcdefghijklmnopqrstuvwxyz0123456789-é"
OPTIONS_SET = ("number 7", "no name", "busy 3 work", "nested none", "true", "0.5")
OPTIONS_OTHER = ("no number", "name second", "calm", "nested 9", "false", "no ratio")
# name: (exit code, lines in order, or a tuple in any order when actors may interleave)
EXPECTED = {
    "receive-frames": (0, ["all kept their locals"]),
    "recursion-limit": (0, ("1 depth 300", "2 depth 300", "other 1")),
    "await-steps": (0, ("1: 99", "2: 99", "3: 99", "4: 99", "5: 99", "6: 100", "7: 100", "printing is not an await")),
    "commit-order": (0, ["400", "0"]),
    "restart-skips-init": (0, ["init", "1110", "1211"]),
    "double-values": (0, ["at -0.8", "1.6", "Infinity", "NaN", "2.0", "1.0e17", "1.0e-5"]),
    "target-list-errors": (1, ["0", "1", "0", "3"]),
    "target-lists": (7, ("130", "5", "3", "3", "1005", "2005", "3005")),
    "unused-slot": (0, ["TERMINATED: actor Sink has ended"]),
    "stage-failed-turn-send": (0, ("a", "sink got a")),
    "enum-messages": (0, ("1", "fire 7", "2", "clear", "idle", "hall", "4", "urgent")),
    "failed-turn-send": (0, ["room for 512", "sink got 5", "sink got 6", "sink got 7", "seen 3"]),
    "array-state": (0, ["100021", "300105", "600314", "rows 3"]),
    "array-state-columns-wait": (0, ["20: 3 1040 21240", "100: 23260 1200 22200", "200: 24300 1400 23400"]),
    "array-state-in-place": (0, ["0 71234", "2 71234", "4 71234", "6 71234", "7 71268", "9 71369"]),
    "array-state-interleaved": (0, ["20: 300 150 20 200", "150: 301 151 21 201 1500",
                                    "300: 301 151 21 201 1500 3000"]),
    "array-state-limit": (0, ["5", "11", "12"]),
    "array-state-private": (0, ("4103", "7101", "4202")),
    "array-state-restart": (0, ["1 40 2", "12 80 4", "125 120 9"]),
    "attached-initializer": (0, ["1"]),
    "attached-state": (0, ["1", "3"]),
    "bounded-mailbox": (0, ["refused some"]),
    "cancelled-requests": (0, ["still serving"]),
    "cancelled-record-requests": (0, ["still serving"]),
    "critical-read-write": (0, ("5", "7")),
    "many-actors": (0, ["full"] * 100),
    "methods-and-fifo": (0, ["0", "1", "2", "3"]),
    "out-of-line-methods": (0, ("2", "4")),
    "output-keeps-turn": (0, [letter + str(i) for i in range(40) for letter in "abcd"]),
    "overlapping-receives": (0, ["start 300", "start 150", "start 20", "end 20 done 1", "end 150 done 2", "end 300 done 3"]),
    "pass-target-lists": (0, ["111"] * 4),
    "restart-fields": (0, ["5", "1", "110", "7", "2", "120"]),
    "private-heaps": (0, ("a19:a", "b19:b")),
    "references-and-union-mail": (0, ("number:1#0", "two:0#1", "number:3#2", "boss done")),
    "restart-budget": (2, []),
    # A slow main sends after the actor has ended; see ALSO.
    "restart-stored-state": (0, ("on_start", "on_start", "101", "saw 1", "106", "saw 5", "tear_down",
                                 "CLOSED: actor Counter is stopping", "TERMINATED: actor Counter has ended")),
    "serial-receives": (0, ["start 300", "end 300 done 1", "start 150", "end 150 done 2", "start 20", "end 20 done 3"]),
    "spawn-inside-actor": (0, ["true"]),
    "start-hooks-and-methods": (0, ["ready", "spawned", "small -1", "tens 121", "large 178"]),
    "option-actor-state": (0, ("nowhere to write", "2", "nowhere to write")),
    "option-state": (0, [line for state in (
        ("no number", "name first", "no mood", "no nested", "no flag", "no ratio"), OPTIONS_SET, OPTIONS_OTHER,
        OPTIONS_OTHER, OPTIONS_SET) for line in state]),
    "supervised-children": (0, ("started", "360")),
    "take-mail": (0, ("odd 11", "loop 129", "even+ 1023")),
    "text-state": (0, ["ab", LONG, LONG]),
    "text-array-state": (0, ["first was renamed by 牛乳を買う, twice",
                             "[ ] renamed by b, twice; [ ] b!; 牛乳を買う,,b,,",
                             "first was renamed by b, twice",
                             "[x] renamed by c, twice; [ ] b!; [ ] c!; 牛乳を買う,,b,,c,,",
                             "first was renamed by c, twice",
                             "[ ] renamed by d, twice; [ ] d!; [ ] c!; gone,,b,,c,,d,,",
                             "first was renamed by d, twice",
                             "[x] renamed by e, twice; [ ] e!; [ ] c!; gone,,b,,c,,d,,e,,",
                             "one e,b,",
                             "first was 牛乳を買う!",
                             "[x] renamed by e, twice; [ ] e!; [ ] c!; one e,b,",
                             "left one e,b,"]),
    # The failed turns are 2, 3 and 4.
    "text-array-state-full": (0, ["1 turn 1, 1 item 1", "2 turn 5, 2 item 5"]),
    "text-array-state-restart": (0, ["turn 1, 40 row 0 of 1+1 / row 39 of 1", "turn 1,turn 2, 80 row 0 of 1+1+2 / row 39 of 2",
                                     "turn 1,turn 2,turn 5, 120 row 0 of 1+1+2+5 / row 39 of 5"]),
    "text-array-state-reuse": (0, ["173231622 " + "0123456789abcdef" * 16, "0123456789abcdef" * 16 + "2190005"]),
}
# Another correct result, where the order depends on timing.
ALSO = {
    "restart-stored-state": ["TERMINATED: actor Counter has ended" if line.startswith("CLOSED") else line
                             for line in EXPECTED["restart-stored-state"][1]],
}
STDIN = {"stage-failed-turn-send": "a\nthrow\n"}
REJECTED = {
    "actor-message-mismatch": "type mismatch", "actor-ref-state-access": "field receiver",
    "array-state-escape": "cannot leak borrowed state",
    "array-state-grown-in-loop": "E_BORROW", "array-state-moved-out": "exclusive owned field",
    "array-state-argument-reads-receiver": "read conflicts", "array-state-argument-reads-size": "read conflicts",
    "array-state-read-in-writing-loop": "read conflicts",
    "array-state-replaced-in-loop": "a borrowed state field cannot be replaced",
    "array-state-objects": "E_STATE", "array-state-write-in-read": "E_MUTABILITY",
    "bare-receive-type": "receive signature", "critical-read-mutation": "exclusive critical-write loan",
    "critical-state-escape": "unbound name s", "critical-suspension": "outside a critical state loan",
    "direct-state-in-mtd": "unbound name self", "direct-state-in-receive": ("constructor-only", "unbound name self"),
    "immutable-critical-write": "lacks the declared effect", "mtd-duplicate": "E_DUPLICATE",
    "nested-critical": "cannot nest", "option-array-state": "E_STATE", "state-never-initialized": "E_INIT",
    "state-without-using": "lacks the declared effect", "unlinked-forward": "E_UNLINKED",
    "enum-guard-not-exhaustive": "E_EXHAUSTIVE", "enum-missing-variant": "E_EXHAUSTIVE",
    "init-assigns-twice": "assigned twice", "init-sends": "init cannot send",
    "integer-match-no-default": "E_EXHAUSTIVE", "ordinary-assign-val": "rebindable",
    "postfix-error-type": "postfix ?", "receives-mismatch": "declared type",
    "slot-spawned-twice": "use after move", "targets-field-unset": "E_INIT",
    "take-mail-in-loop": "loop-carried", "take-mail-read-after-branch": "use after move",
    "take-mail-twice": "use after move", "take-mail-while-lent": "E_BORROW",
    "take-stage-mail-in-loop": "loop-carried",
    "targets-in-critical": "inside a critical state loan", "targets-owned-payload": "E_TYPE",
    "targets-read-field": "unbound name self", "targets-replaced": "exclusive critical-write loan",
    "targets-state-read": "E_SEALED", "targets-unused-report": "E_UNUSED",
    "targets-without-effect": "using state.read", "targets-wrong-actor": "does not receive",
    "targets-wrong-payload": "type mismatch",
    "init-sets-on-one-path": "on every path or on none",
    "targets-taken-in-loop": ("loop-carried", "moved by a round of the loop"),
    "targets-unmarked-slot": "copy! or take!",
    "targets-unmarked-spawn": "copy! or take!", "targets-used-after-take": "use after move",
}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--backend", default="cranelift", choices=("cranelift", "llvm"))
    parser.add_argument("--cc", default="clang")
    parser.add_argument("--compiler", required=True, type=Path)
    parser.add_argument("--native-builder", required=True, type=Path,
                        help="build-native-source-cli.sh from the native runtime")
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--carriers", default="2,4,10")
    parser.add_argument("--sanitize", action="store_true")
    parser.add_argument("--jobs", type=int, default=4)
    args = parser.parse_args()
    found = {kind: {path.stem for path in (PROGRAMS / kind).glob("*.atto")} for kind in ("pass", "reject")}
    assert found == {"pass": set(EXPECTED), "reject": set(REJECTED)}, "program list and expectations differ"
    with tempfile.TemporaryDirectory(prefix="atto-mail-actors-") as raw:
        work = Path(raw).resolve()

        def compile(source, name):
            obj = work / f"{name}.o"
            if args.backend == "cranelift":
                result = subprocess.run([args.compiler, "emit-hosted-nominal-object-v1", source], capture_output=True)
                obj.write_bytes(result.stdout)
                return result.returncode, result.stderr.decode(), obj
            module = work / f"{name}.ll"
            result = subprocess.run([args.compiler, "--emit-nominal-llvm-v1", source, "-o", module],
                                    capture_output=True, text=True)
            if result.returncode == 0:
                subprocess.run([args.cc, "-Wno-override-module", "-O2", "-c", module, "-o", obj], check=True)
            return result.returncode, result.stderr, obj

        def reject(name):
            code, text, _ = compile(PROGRAMS / "reject" / f"{name}.atto", name)
            assert code != 0, f"{name}: compiler accepted an invalid program"
            expected = REJECTED[name] if isinstance(REJECTED[name], tuple) else (REJECTED[name],)
            assert any(message in text for message in expected), f"{name}: {text}"

        def build(name):
            code, text, obj = compile(PROGRAMS / "pass" / f"{name}.atto", name)
            assert code == 0, f"{name}: {text}"
            subprocess.run(["bash", args.native_builder, obj, work / name], check=True, stdout=subprocess.DEVNULL,
                           env={**os.environ, "SANITIZE": "1" if args.sanitize else "0",
                                "ATTO_RUNTIME_OBJECTS": str(work / "runtime")})

        def run(case):
            name, carriers = case
            code, lines = EXPECTED[name]
            result = subprocess.run([work / name / "native-cli", "--carriers", carriers, "--"],
                                    input=STDIN.get(name, ""), capture_output=True, text=True, timeout=120)
            actual = result.stdout.splitlines()
            matches = sorted(actual) == sorted(lines) if isinstance(lines, tuple) else actual == lines
            matches = matches or name in ALSO and sorted(actual) == sorted(ALSO[name])
            assert result.returncode == code and matches, \
                f"{name} on {carriers} carriers: exit {result.returncode}\n{result.stdout}\n{result.stderr}"

        with concurrent.futures.ThreadPoolExecutor(max_workers=args.jobs) as pool:
            list(pool.map(reject, REJECTED))
            names = list(EXPECTED)
            build(names[0])  # compiles the shared runtime objects
            list(pool.map(build, names[1:]))
            cases = [(name, carriers) for name in EXPECTED for carriers in args.carriers.split(",")]
            list(pool.map(run, cases * args.rounds))
    print(f"ATTO_NATIVE_MAIL_ACTORS_PASS backend={args.backend} programs={len(EXPECTED)} rejected={len(REJECTED)} "
          f"carriers={args.carriers} rounds={args.rounds} sanitized={int(args.sanitize)}")


if __name__ == "__main__":
    main()
