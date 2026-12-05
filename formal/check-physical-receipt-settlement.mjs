import {readFileSync} from 'node:fs';
import {spawnSync} from 'node:child_process';
import assert from 'node:assert/strict';
const model=readFileSync('formal/PhysicalReceiptSettlement.smt2','utf8');
const companion=readFileSync('formal/PhysicalReceiptSettlementMutations.smt2','utf8');
function solve(source,expectedLength){
  const r=spawnSync('z3',['-in','-T:30'],{input:source,encoding:'utf8',timeout:40000,maxBuffer:1048576});
  assert.ifError(r.error); assert.equal(r.status,0,r.stderr); assert.equal(r.stderr,'');
  const lines=r.stdout.trim().split(/\r?\n/);
  assert.equal(lines.length,expectedLength);assert.ok(lines.every(x=>x==='sat'||x==='unsat'));
  return lines;
}
assert.deepEqual(solve(model,9),[...Array(6).fill('unsat'),...Array(3).fill('sat')]);
assert.deepEqual(solve(companion,9),[...Array(7).fill('unsat'),...Array(2).fill('sat')]);
const mutants=[
  ['ignore-owner','(= owner target)','true',0],
  ['ignore-generation','(= generation presented)','true',1],
  ['ignore-charge','(= charge bytes)','true',2],
  ['allow-empty','(distinct charge zero)))','true))',3],
  ['skip-refund','(ite admit (bvsub used charge) used)','used',4],
  ['skip-generation','(ite admit (bvadd generation one) generation)','generation',5],
  ['skip-clear','(ite admit zero charge)','charge',6],
];
for(const [name,old,next,index] of mutants){
  // The matching owner/generation expressions also occur in controls, so
  // mutate only the admission definition and leave all obligations intact.
  let altered;
  if(index<4){
    const line=companion.split('\n').find(x=>x.startsWith('(define-fun admit '));
    assert.ok(line);assert.equal(line.split(old).length,2,name);
    altered=companion.replace(line,line.replace(old,next));
  }else{
    assert.equal(companion.split(old).length,2,name);
    altered=companion.replace(old,next);
  }
  assert.equal(solve(altered,9)[index],'sat',name);
  console.log('PHYSICAL_RECEIPT_MUTANT_DETECTED',name);
}
console.log('PHYSICAL_RECEIPT_PARITY_PASS obligations=13 controls=5 mutations=7 scope=abstract_only');
