// Abstract serialized callback model: mutate actual transition definitions.
import { readFileSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import assert from 'node:assert/strict';
const bytes = readFileSync(new URL('./model.smt2', import.meta.url));
const blob = createHash('sha1').update(`blob ${bytes.length}\0`).update(bytes).digest('hex');
assert.equal(blob, '4c069d6ab677c17187144d1d6f771b8a5c34f5fe');
const model = bytes.toString('utf8');
const expected = [...Array(7).fill('unsat'), ...Array(6).fill('sat')];
const phase = '(ite admitted (ite due (- (+ p w) I) (+ p w)) p)';
const mutants = [
  ['reset-phase', phase, `(ite reset 0 ${phase})`, 6],
  ['allow-reentry', '(and (= event 0) (not busy) (<= 1 w) (<= w I))', '(and (= event 0) (<= 1 w) (<= w I))', 2],
  ['exception-rollback', phase, `(ite (and busy (= event 3)) 0 ${phase})`, 5],
  ['exception-fence-stuck', '(ite finish false (or busy due))', '(ite (and finish (= event 2)) false (or busy due))', 5],
];
function solve(input) {
  const r = spawnSync('z3', ['-in', '-smt2'], { input, encoding: 'utf8', timeout: 60000 });
  assert.ifError(r.error);
  assert.equal(r.status, 0, r.stderr);
  assert.equal(r.signal, null);
  assert.equal(r.stderr, '');
  const results = r.stdout.trimEnd().split(/\r?\n/);
  assert.equal(results.length, expected.length);
  assert.ok(results.every(x => x === 'sat' || x === 'unsat'));
  return results;
}
assert.deepEqual(solve(model), expected);
for (const [name, before, after, query] of mutants) {
  assert.equal(model.split(before).length, 2, `mutation target: ${name}`);
  assert.notEqual(before, after);
  assert.equal(expected[query - 1], 'unsat');
  assert.equal(solve(model.replace(before, after))[query - 1], 'sat', name);
  console.log(`CALLBACK_MUTANT_DETECTED ${name} ${query}`);
}
console.log('CALLBACK_MUTATION_PASS 7 UNSAT 6 SAT 4 MUTANTS ABSTRACT_ONLY');
