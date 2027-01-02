#!/usr/bin/env bash
# Focused lowering probe. Run from the repository root after building the compiler.
# Unsupported syntax, missing toolchains and guest failures must remain visible.
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cat > "$work/guest.atto" <<'ATTO'
pub fnc child(int node, bool right) -> Option<int> {
  if node <= 0 || node >= 4611686018427387904 then return None; fi
  if right then return Some(node + node + 1); fi
  return Some(node + node);
}
fnc matches_child(Option<int> value, int expected) -> bool {
  return match value over
    on Some(item) -> { return item eq expected; }
    on None -> { return expected eq -1; }
  end;
}
pub fnc main() -> int {
  if matches_child(child(4, false), 8) eq false then return 44; fi
  if matches_child(child(3, true), 7) eq false then return 45; fi
  if matches_child(child(4611686018427387903, true), 9223372036854775807) eq false then return 46; fi
  if matches_child(child(4611686018427387904, false), -1) eq false then return 48; fi
  if matches_child(child(-9223372036854775808, true), -1) eq false then return 49; fi
  if matches_child(child(0, false), -1) eq false then return 50; fi
  return 100;
}
ATTO
# Require two independently compiled faults to reach their first failing case.
sed 's/return Some(node + node + 1);/return Some(node + node + 0);/' "$work/guest.atto" > "$work/45.atto"
sed 's/if node <= 0 || node >= 4611686018427387904/if node < 0 || node >= 4611686018427387904/' "$work/guest.atto" > "$work/50.atto"
cmp -s "$work/guest.atto" "$work/45.atto" && exit 1
cmp -s "$work/guest.atto" "$work/50.atto" && exit 1
cp "$work/guest.atto" "$work/100.atto"
for expected in 100 45 50; do
  timeout 120 cargo run --locked --quiet -- run "$work/$expected.atto" > "$work/out"
  test "$(cat "$work/out")" = "$expected"
done
echo 'TREE_CHILD_OPTION_PASS backend=cranelift controls=2'
