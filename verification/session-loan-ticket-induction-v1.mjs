// MODEL_ONLY: replay exact symbolic induction and full-width negative controls.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {spawnSync} from 'node:child_process';
const s=readFileSync(new URL('./session-loan-ticket-induction-v1.smt2',import.meta.url),'utf8');
const expected=[...Array(12).fill('unsat'),...Array(8).fill('sat')];
function solve(model){
  const r=spawnSync('z3',['-in','-smt2'],{input:model,encoding:'utf8',timeout:60000,maxBuffer:65536});
  assert.ok(!r.error&&!r.signal&&r.status===0&&r.stderr==='','solver process failed');
  assert.ok(typeof r.stdout==='string'&&r.stdout.endsWith('\n'),'missing transcript terminator');
  const rows=r.stdout.slice(0,-1).split('\n');
  assert.equal(rows.length,expected.length);
  assert.ok(rows.every(x=>x==='sat'||x==='unsat'),'unknown or malformed response');
  return rows;
}
assert.deepEqual(solve(s),expected);
const mutations=[
 ['omit-epoch','(and (= presented_epoch epoch) (= presented_seq seq))','(= presented_seq seq)',2],
 ['omit-sequence','(and (= presented_epoch epoch) (= presented_seq seq))','(= presented_epoch epoch)',2],
 ['borrow-admit','(= op 2) (= phase 0) (not loan) (legal client msg)','(= op 2) (= phase 0) (legal client msg)',3],
 ['early-reply','(= op 4) (= phase 2) auth','(= op 4) (or (= phase 1) (= phase 2)) auth',5],
 ['wrong-reply','(= op 4) (= phase 2) auth (= msg pending)','(= op 4) (= phase 2) auth',5],
 ['early-finish','(= op 6) (= phase 0) (= client 2) (not loan)','(= op 6) (= phase 0) (not loan)',8],
 ['wrap-sequence','(legal client msg) (distinct seq max64)','(legal client msg)',9],
 ['wrap-epoch','(or (= phase 3) (= phase 4)) (distinct epoch max64)','(or (= phase 3) (= phase 4))',10],
 ['cancel-mints-ready','(ite (or cancel-ok abort-ok) 3 (ite finish-ok 4 phase))','(ite (or cancel-ok abort-ok) 0 (ite finish-ok 4 phase))',7]
];
for(const [name,old,replacement,index] of mutations){
  assert.equal(s.split(old).length,2,'ambiguous mutation target '+name);
  assert.equal(expected[index],'unsat');
  const result=solve(s.replace(old,replacement));
  assert.equal(result[index],'sat','mutant survived '+name);
  console.log('MUTATION_COUNTEREXAMPLE',name,index+1);
}
console.log('SESSION_LOAN_TICKET_INDUCTION_PASS model_only=true obligations=12 positive_controls=8 mutants=9');
