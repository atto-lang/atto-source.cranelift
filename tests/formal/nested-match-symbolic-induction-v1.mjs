import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {fileURLToPath} from 'node:url';
const path = fileURLToPath(new URL('./nested-match-symbolic-induction-v1.smt2', import.meta.url));
const statuses = execFileSync('z3', ['-smt2', path], {encoding:'utf8',timeout:30000}).trim().split(/\r?\n/);
assert.deepEqual(statuses,[...Array(9).fill('unsat'),...Array(5).fill('sat')]);
console.log('NESTED_MATCH_SYMBOLIC_INDUCTION_PASS obligations=9 controls=5 scope=ABSTRACT_REFERENCE_ONLY');
