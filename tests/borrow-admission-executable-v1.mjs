// Adapter contract corpus. A subprocess result alone cannot attest compiler or guest execution.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, writeFileSync, rmSync, mkdirSync, lstatSync, readFileSync, realpathSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, isAbsolute } from 'node:path';
import { createHash } from 'node:crypto';
import { rejectedOutputClean, sourceIntact } from './borrow-admission-output-v1.mjs';

const profiles = ['explicit-legacy', 'borrow-default-v1'];
const cell = 'define class ParityCell as\n  pub let int value = 0;\nend\n';
const writer = formal => 'fnc change(' + formal + '): void {\n  cell.value = 42;\n  return;\n}\n';
const main = body => 'pub fnc main(): int {\n  let mut ParityCell cell = new ParityCell();\n  ' + body + '\n}\n';
function cases(profile) {
  const target = profile === 'borrow-default-v1';
  const ro = target ? 'borrow! ParityCell cell' : 'borrow ParityCell cell';
  const rw = target ? 'borrow! mut ParityCell cell' : 'borrow mut ParityCell cell';
  const readArg = target ? 'borrow! cell' : 'rt borrow cell';
  const writeArg = target ? 'borrow! mut cell' : 'rt borrow mut cell';
  const result = [
    { id: 'explicit-readonly-write', source: cell + writer(ro) + main('change(' + readArg + '); return cell.value;'), reject: true },
    { id: 'explicit-exclusive-write', source: cell + writer(rw) + main('change(' + writeArg + '); return cell.value;'), exit: 42 },
    { id: 'read-loan-retains-owner', source: cell + 'fnc inspect(' + ro + '): int { return cell.value; }\n' + main('cell.value = 21; val first: int = inspect(' + readArg + '); return first + cell.value;'), exit: 42 },
  ];
  if (target) result.push(
    { id: 'inferred-writer-bare-call', source: cell + writer('ParityCell cell') + main('change(cell); return cell.value;'), reject: true },
    { id: 'inferred-writer-mut-call', source: cell + writer('ParityCell cell') + main('change(mut cell); return cell.value;'), exit: 42 },
    { id: 'implicit-read-retains-owner', source: cell + 'fnc inspect(ParityCell cell): int { return cell.value; }\n' + main('cell.value = 21; val first: int = inspect(cell); return first + cell.value;'), exit: 42 },
  );
  return result;
}
// Match a semantic ownership diagnostic, not generic parser, name, or arity errors.
const denied = /(?:E_MUTABILITY|E_BORROW_MUT_REQUIRED|E_BORROW_CONFLICT|ownership violation: cannot mutate through shared class borrow\b|(?:read.only|immutable|shared) (?:borrow|binding|loan|parameter|reference)|(?:mutation|write|mutable borrow).{0,90}(?:requires|denied|not allowed|forbidden))/i;
const unrelated = /(?:expected expression|expected non-keyword|NATIVE_OWNERSHIP_INTRINSIC_RESERVED|cannot be redefined|unknown (?:type|function|identifier)|unsupported syntax|syntax error|wrong arity|internal compiler error|traceback|segmentation fault)/i;
function cleanProcess(r) {
  return !r.error && !r.signal && Number.isInteger(r.status) && typeof r.stdout === 'string' && typeof r.stderr === 'string';
}
function rejection(r) {
  return cleanProcess(r) && r.status === 1 && r.stdout === '' && denied.test(r.stderr) && !unrelated.test(r.stderr);
}
function compiled(r) { return cleanProcess(r) && r.status === 0 && r.stderr.trim() === ''; }
function guestPassed(r, exit) { return cleanProcess(r) && r.status === exit && r.stdout === '' && r.stderr === ''; }
function selfTest() {
  const r = (status, stdout = '', stderr = '', extras = {}) => ({ status, stdout, stderr, signal: null, ...extras });
  assert(rejection(r(1, '', 'E_MUTABILITY: cannot mutate read-only binding')));
  assert(rejection(r(1, '', 'oreslang-llvmc: ownership violation: cannot mutate through shared class borrow [file: explicit-readonly-write.ores]')));
  for (const bad of [
    r(0, '', 'E_MUTABILITY'), r(2, '', 'E_MUTABILITY'), r(1, 'partial IR', 'E_MUTABILITY'), r(1, ' ', 'E_MUTABILITY'),
    r(1, '', 'NATIVE_OWNERSHIP_INTRINSIC_RESERVED: cannot be redefined'),
    r(1, '', 'ownership violation: unrelated ownership error'),
    r(1, 'partial IR', 'ownership violation: cannot mutate through shared class borrow'),
    r(1, '', 'expected expression: ownership violation: cannot mutate through shared class borrow'),
    r(1, '', 'expected expression: E_MUTABILITY'), r(null, '', 'E_MUTABILITY', {signal:'SIGSEGV'}),
    r(1, '', 'E_MUTABILITY', {error:new Error('timeout')}),
  ]) assert(!rejection(bad));
  assert(compiled(r(0, 'artifact')));
  assert(!compiled(r(0, '', 'warning')));
  assert(guestPassed(r(42),42));
  assert(!guestPassed(r(42,'unexpected'),42));
  assert(!guestPassed(r(42,'','warning'),42));
  assert(!guestPassed(r(0),42));
  for (const profile of profiles) {
    const entries=cases(profile);
    assert.equal(new Set(entries.map(c=>c.id)).size, entries.length);
    assert(entries.some(c=>c.reject) && entries.some(c=>c.exit===42));
    assert(entries.every(c=>!c.source.includes('define class Box ')));
  }
  console.log('BORROW_ADMISSION_HARNESS_SELF_TEST_PASS (not compiler evidence)');
}
function run(profile, adapter, synthetic = false) {
  assert(profiles.includes(profile), 'choose an explicit ownership profile');
  assert(isAbsolute(adapter), 'adapter must be an absolute executable path');
  const scope=synthetic?'SYNTHETIC_HARNESS_ONLY':'ADAPTER_CONTRACT_ONLY';
  const originalAdapter=lstatSync(adapter);
  assert(originalAdapter.isFile(), 'adapter must be a regular file (not a symlink)');
  const adapterDigest=createHash('sha256').update(readFileSync(adapter)).digest('hex');
  function adapterIntact() {
    try {
      const now=lstatSync(adapter);
      return now.isFile() && now.dev===originalAdapter.dev && now.ino===originalAdapter.ino &&
        now.mode===originalAdapter.mode && createHash('sha256').update(readFileSync(adapter)).digest('hex')===adapterDigest;
    } catch { return false; }
  }
  // The adapter compares its cwd with the source directory, so the root must be free of links (macOS /var).
  const dir=mkdtempSync(join(realpathSync(tmpdir()),'atto-borrow-admission-'));
  const results=[];
  // Adapter contract: resolve tool paths independently; all case-local output must stay in cwd.
  const invoke=(phase,path,cwd)=>{
    assert(adapterIntact(),'ADAPTER_IDENTITY_CHANGED');
    const result=spawnSync(adapter,[phase,path,profile],{cwd,encoding:'utf8',timeout:90000,maxBuffer:8*1024*1024,shell:false});
    assert(adapterIntact(),'ADAPTER_IDENTITY_CHANGED');
    return result;
  };
  try {
    for (const c of cases(profile)) {
      const caseDir=join(dir,c.id);
      mkdirSync(caseDir);
      const path=join(caseDir,c.id+(profile==='explicit-legacy'?'.ores':'.atto'));
      writeFileSync(path,c.source,{flag:'wx'});
      const originalDirectory=lstatSync(caseDir, {bigint:true});
      const originalSource=lstatSync(path, {bigint:true});
      const build=invoke('compile',path,caseDir);
      let pass=false, detail='';
      if(c.reject) {
        const clean=rejectedOutputClean(caseDir,path,c.source,originalDirectory,originalSource);
        pass=rejection(build) && clean;
        if(!pass) detail=!clean?'rejected compile changed source or left case-local output':'expected semantic rejection; status='+build.status+' stderr='+String(build.stderr).slice(0,500);
      } else if(compiled(build)) {
        const intact=()=>sourceIntact(caseDir,path,c.source,originalDirectory,originalSource);
        if(!intact()) detail='successful compile changed source identity or bytes';
        else {
          const guest=invoke('execute',path,caseDir);
          pass=guestPassed(guest,c.exit) && intact();
          if(!pass) detail=!intact()?'execution changed source identity or bytes':'guest status='+guest.status+' stderr='+String(guest.stderr).slice(0,500);
        }
      } else detail='compile status='+build.status+' stderr='+String(build.stderr).slice(0,500);
      results.push({id:c.id,source_sha256:createHash('sha256').update(c.source).digest('hex'),status:pass?'pass':'fail',detail});
    }
  } finally { rmSync(dir,{recursive:true,force:true}); }
  console.log(JSON.stringify({scope,profile,adapter_sha256:adapterDigest,results},null,2));
  assert(results.length===cases(profile).length && results.every(r=>r.status==='pass'),'BORROW_ADMISSION_INCOMPLETE');
  console.log('BORROW_ADMISSION_'+scope+'_PASS '+profile+' cases='+results.length+' adapter_sha256='+adapterDigest);
}
if(process.argv[2]==='--self-test' && process.argv.length===3) selfTest();
else if(process.argv.length===5 && process.argv[2]==='--synthetic') run(process.argv[3],process.argv[4],true);
else if(process.argv.length===4) run(process.argv[2],process.argv[3]);
else throw new Error('usage: node borrow-admission-executable-v1.mjs --self-test | [--synthetic] <profile> <absolute-compiler-adapter>');
