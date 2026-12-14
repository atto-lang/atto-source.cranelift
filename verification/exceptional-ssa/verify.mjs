// Shared exceptional SSA mathematical qualification. No compiler/guest claim.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {spawnSync} from 'node:child_process';

const root = new URL('./', import.meta.url);
const transcript = (n, m) => [...Array(n).fill('unsat'), ...Array(m).fill('sat')];
const baseline = transcript(6, 4);
const induction = transcript(8, 2);
const wire = rows => rows.join('\n') + '\n';

function decode(run, count) {
  if (run.error || run.signal || run.status !== 0 || run.stderr !== '')
    throw Error('solver process failed or produced stderr');
  if (typeof run.stdout !== 'string' || !run.stdout.endsWith('\n'))
    throw Error('malformed solver transcript');
  const rows = run.stdout.slice(0, -1).split('\n');
  if (rows.length !== count || rows.some(row => row !== 'sat' && row !== 'unsat'))
    throw Error('invalid solver response count or token');
  return rows;
}
function substitute(model, old, replacement, index, expected) {
  if (model.split(old).length !== 2 || expected[index] !== 'unsat')
    throw Error('invalid mutation target or obligation');
  return model.replace(old, replacement);
}
function solve(model, expected) {
  return decode(spawnSync('z3', ['-in', '-smt2'], {
    input: model, encoding: 'utf8', timeout: 60000, maxBuffer: 65536,
  }), expected.length);
}
function replay(label, model, expected, mutants) {
  assert.deepEqual(solve(model, expected), expected, label + ' baseline');
  for (const [name, old, replacement, index] of mutants) {
    const mutated = substitute(model, old, replacement, index, expected);
    const actual = solve(mutated, expected);
    assert.equal(actual[index], 'sat', label + '/' + name);
    console.log('EXCEPTIONAL_SSA_MUTANT_DETECTED', label, name);
  }
}
function negativeControls() {
  const good = {status:0, signal:null, stderr:'', stdout:wire(baseline)};
  assert.deepEqual(decode(good,10), baseline);
  const bad = [
    {status:1}, {status:null}, {signal:'SIGTERM'}, {error:Error('timeout')},
    {stderr:'warning'}, {stdout:''}, {stdout:wire(baseline).trimEnd()},
    {stdout:wire(baseline).replace('unsat','unknown')},
    {stdout:wire(baseline)+'sat\n'}, {stdout:wire(baseline.slice(1))},
    {stdout:wire(baseline).replace('unsat','unsat ')},
    {stdout:wire(baseline).replace('unsat','UNSAT')},
    {stdout:wire(baseline.slice(1))+'\n'},
  ];
  for (const patch of bad) assert.throws(()=>decode({...good,...patch},10));
  assert.throws(()=>substitute('a a','a','b',0,baseline));
  assert.throws(()=>substitute('a','missing','b',0,baseline));
  assert.throws(()=>substitute('a','a','b',6,baseline));
  assert.equal(substitute('a','a','b',0,baseline),'b');
  console.log('EXCEPTIONAL_SSA_RUNNER_NEGATIVE_CONTROLS_PASS cases=16');
}
negativeControls();
if (process.argv.length !== 2) throw Error('unexpected proof runner arguments');
const boundedModel = readFileSync(new URL('exceptional_ssa.smt2',root),'utf8');
const expected = readFileSync(new URL('expected.txt',root),'utf8');
assert.equal(expected, wire(baseline));
replay('bounded', boundedModel, baseline, [
  ['ignore-fault','(and running (not fault))','running',0],
  ['ignore-running','(and running (not fault))','(not fault)',0],
  ['always-normal-value','(ite normal v2 fallback)','v2',3],
  ['earlier-ssa-value','(ite normal v2 fallback)','(ite normal v0 fallback)',5],
  ['always-fallback','(ite normal v2 fallback)','fallback',5],
  ['wrong-final-slot','(step m1 (= m1 #b011) f2 #b100)','(step m1 (= m1 #b011) f2 #b001)',0],
  ['wrong-middle-slot','(step m0 (= m0 #b001) f1 #b010)','(step m0 (= m0 #b001) f1 #b100)',0],
]);
const prefixModel = readFileSync(new URL('exceptional_ssa_prefix.smt2',root),'utf8');
replay('induction', prefixModel, induction, [
  ['advance-terminal','(ite advance 1 0)','(ite (not fault) 1 0)',3],
  ['initialize-on-fault','(and (= status 0) (not fault))','(= status 0)',2],
  ['publish-partial','(ite (= next_status 2) next_last fallback)','next_last',6],
  ['premature-completion','(ite (= (+ k 1) n) 2 0)','2',5],
  ['stale-last','(ite advance incoming last)','last',4],
]);
console.log('EXCEPTIONAL_SSA_UNIFIED_PASS abstract_unsat=14 witness_sat=6 mutants=12/12 mutant_responses=120 guest=NOT_EXECUTED');
