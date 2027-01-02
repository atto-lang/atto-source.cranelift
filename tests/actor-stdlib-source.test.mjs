// Source-contract checks only. The behaviour is checked by the guest program of
// atto-common-source, which runs every combination.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const source = readFileSync(new URL("../stdlib/actor/policy.atto", import.meta.url), "utf8");
const functions = [
  "actor_mailbox_admissible", "actor_future_transition_valid",
  "actor_lifecycle_transition_valid", "actor_should_restart",
  "actor_restart_first", "actor_restart_end_exclusive",
  "actor_restart_budget_allows", "actor_next_generation",
  "actor_failure_notifies_supervisor", "actor_cancel_request_admissible",
  "actor_stop_request_admissible", "actor_stop_completion_admissible",
  "actor_restart_generation_admissible", "actor_supervisor_notice_admissible",
  "actor_reply_admissible"
];

test("actor policy APIs are file-scope functions without a namespace header or module", () => {
  assert.doesNotMatch(source, /^\s*use\s+(?:folder\s+)?namespace\b/m);
  assert.doesNotMatch(source, /\bdefine\s+(?:pub\s+)?module\b/);
  assert.doesNotMatch(source, /\b(?:native|extern|Java\.type|require\(|import\s+java)\b/);
  for (const name of functions) {
    assert.match(source, new RegExp("pub fnc " + name + "\\("));
  }
});
test("restart and physical stop policies remain fail-closed", () => {
  assert.match(source, /return pending <= maximum - requested;/);
  assert.match(source, /if current >= 2147483647 do return -1;/);
  assert.match(source, /if kind == 3 do return true;/);
  assert.match(source, /if old_quiescent == false do return false;/);
  assert.match(source, /return physical_quiescent;/);
});
