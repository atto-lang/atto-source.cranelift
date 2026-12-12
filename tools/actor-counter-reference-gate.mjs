// Source-only gate: execute pinned fixtures and mathematical references, never a guest.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const root = fileURLToPath(new URL('../', import.meta.url));
const pins = {
  'contracts/actor-counter-identical-source-v1/corpus.json': '526595b444aaf761dc75c44ad9b39a08d45341aa',
  'tools/actor-counter-parity.mjs': 'cefef62458f8e50790ee40a49d9cf21ac1d676ef',
  'tests/actor-counter-parity.test.mjs': 'f3cf178210d45e0a3dd1c588cea8c2ce2c5be240',
  'formal/CounterV2DetachedSnapshotReference.mjs': 'ab4100d494f5e4339cbd3c5f32c6c2e1121aba03',
  'formal/CounterV2ActorProductReference.mjs': '57e7133b16c42737f3f261fddf0db0181052688e',
  'formal/CounterV2SnapshotRetirementReference.mjs': '8a2c71e714f3631ca6957b22d98a04bcbeaf9857',
  'formal/CounterV2SnapshotRetirementInduction.smt2': '73e5187b6d44967d090d532b64b9d8978162f297',
  'formal/CounterV2SnapshotRetirementInduction.expected.txt': 'a03332f28135f92c7d7f867b8dc20ea4c59dc307',
};
function verifyPins() {
  for (const [name, sha] of Object.entries(pins)) {
    const bytes = readFileSync(path.join(root, name));
    const actual = createHash('sha1').update(`blob ${bytes.length}\0`).update(bytes).digest('hex');
    assert.equal(actual, sha, `reference input drift: ${name}`);
  }
}
function run(command, args) {
  const p = spawnSync(command, args, { cwd: root, encoding: 'utf8', timeout: 60000, maxBuffer: 1024 * 1024 });
  if (p.error) throw p.error;
  assert.equal(p.signal, null, `${command} terminated by ${p.signal}`);
  assert.equal(p.status, 0, `${command} failed: ${p.stderr}\n${p.stdout}`);
  assert.equal(p.stderr, '', `${command} wrote diagnostics`);
  return p.stdout;
}
function model(name, expected) {
  const result = JSON.parse(run(process.execPath, [`formal/${name}.mjs`]));
  for (const [key, value] of Object.entries(expected)) assert.deepEqual(result[key], value, `${name}: ${key}`);
  return result;
}
verifyPins();
const tap = run(process.execPath, ['--test', '--test-reporter=tap', 'tests/actor-counter-parity.test.mjs']);
for (const line of ['# tests 5', '# pass 5', '# fail 0', '# cancelled 0', '# skipped 0', '# todo 0']) {
  assert.equal(tap.split(/\r?\n/).filter(x => x === line).length, 1, `missing/ambiguous test result: ${line}`);
}
model('CounterV2DetachedSnapshotReference', {cases:103334,overflows:52920,stops:22404,fixture:'1|3|6|10',mutants:{ignoreStop:18702,commitOverflow:52920,publishOverflow:52920,staleSnapshot:73760,sendInsideLoan:77080}});
model('CounterV2ActorProductReference', {states:1024,transitions:26624,commutations:173056,staleRejects:12288,restarts:448,mutants:{ignoreStop:4096,ignoreGeneration:6912,overflowWrite:1280,crossActorWrite:5008,wrongDestination:5632}});
model('CounterV2SnapshotRetirementReference', {states:86,transitions:1376,covers:{twoReaders:true,writer:true,detached:true,retiringLoan:true,retiringReceipt:true,reclaimed:true},mutants:{overlapWriter:12,admitAfterStop:28,publishUnderLoan:16,wrongSnapshot:16,publishAfterStop:36,reclaimOutstanding:40,cancelLoan:56,lostUpdate:12,lostRelease:56}});
const expected = readFileSync(path.join(root, 'formal/CounterV2SnapshotRetirementInduction.expected.txt'), 'utf8');
assert.equal(expected, 'unsat\n'.repeat(7) + 'sat\n'.repeat(5), 'unexpected proof inventory');
assert.equal(run('z3', ['-smt2', 'formal/CounterV2SnapshotRetirementInduction.smt2']).replace(/\r\n/g, '\n'), expected, 'SMT result mismatch');
verifyPins();
console.log(JSON.stringify({status:'REFERENCE_PASS',pinnedInputs:8,corpusTests:5,models:3,smtChecks:12,guestExecuted:false}));
