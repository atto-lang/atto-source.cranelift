// Replay the exact canonical model plus the inductive ghost-ledger extension.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
function pinned(name, sha) {
  const data = readFileSync(new URL(name, import.meta.url));
  assert.equal(createHash('sha1').update(`blob ${data.length}\0`).update(data).digest('hex'), sha);
  return data.toString('utf8');
}
const source = pinned('./model.smt2', '4c069d6ab677c17187144d1d6f771b8a5c34f5fe') + pinned('./history.smt2', '04a7a01bf35bcc3e6d6c81966ecf6bd73740035a');
const expected = [...Array(7).fill('unsat'), ...Array(6).fill('sat'), ...Array(5).fill('unsat'), ...Array(3).fill('sat')];
function solve(input) {
  const r = spawnSync('z3', ['-in', '-smt2'], {input, encoding:'utf8', timeout:60000});
  assert.ifError(r.error);
  assert.equal(r.status, 0, r.stderr);
  assert.equal(r.signal, null);
  assert.equal(r.stderr, '');
  const result = r.stdout.trimEnd().split(/\r?\n/);
  assert.equal(result.length, expected.length);
  assert.ok(result.every(x => x === 'sat' || x === 'unsat'));
  return result;
}
assert.deepEqual(solve(source), expected);
const mutants = [
  ['forget-total-on-reset', '(ite admitted (+ A w) A)', '(ite reset 0 (ite admitted (+ A w) A))'],
  ['drop-epoch-charge', '(ite reset 0 (ite admitted (+ E w) E))', '(ite reset 0 E)'],
  ['lose-attempt', '(ite due (+ calls 1) calls)', 'calls'],
  ['reset-phase', '(ite admitted (ite due (- (+ p w) I) (+ p w)) p)', '(ite reset 0 (ite admitted (ite due (- (+ p w) I) (+ p w)) p))'],
];
for (const [name, before, after] of mutants) {
  assert.equal(source.split(before).length, 2, name);
  assert.equal(solve(source.replace(before, after))[14], 'sat', name);
  console.log('HISTORY_MUTANT_DETECTED', name);
}
console.log('CALLBACK_HISTORY_PASS 12 UNSAT 9 SAT 4 MUTANTS ABSTRACT_ONLY');
