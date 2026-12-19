// Synthetic subprocess contract tests; no compiler or guest evidence.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, writeFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createHash } from 'node:crypto';

const harness = fileURLToPath(new URL('./borrow-admission-executable-v1.mjs', import.meta.url));
const adapter = `#!/usr/bin/env node
const fs = require('node:fs');
const path = require('node:path');
const [phase, source] = process.argv.slice(2);
if (path.dirname(source) !== process.cwd()) process.exit(3);
const negative = /^(explicit-readonly-write|inferred-writer-bare-call)\\./.test(path.basename(source));
const mode = process.env.TEST_MODE;
if (phase === 'compile') {
  if (mode === 'adapter-mutate') fs.appendFileSync(process.argv[1], '\\n// changed\\n');
  if (negative) {
    if (mode === 'artifact') fs.writeFileSync('guest.wasm', 'partial');
    if (mode === 'mutate') fs.writeFileSync(source, 'changed');
    if (mode === 'reject-touch') fs.utimesSync(source, 1, 1);
    console.error('E_MUTABILITY: cannot mutate read-only binding');
    process.exit(1);
  }
  if (mode === 'compile-touch') fs.utimesSync(source, 1, 1);
  if (mode === 'compile-chmod') fs.chmodSync(source, 0o400);
  if (mode === 'compile-mutate') fs.writeFileSync(source, 'changed');
  if (mode === 'compile-replace') { const b=fs.readFileSync(source); fs.renameSync(source,'original'); fs.writeFileSync(source,b); }
  fs.writeFileSync('synthetic-only', 'compiled');
  process.exit(0);
}
if (phase === 'execute' && !negative && fs.readFileSync('synthetic-only', 'utf8') === 'compiled') {
  if (mode === 'execute-touch') fs.utimesSync(source, 1, 1);
  if (mode === 'execute-mutate') fs.writeFileSync(source,'changed');
  process.exit(42);
}
process.exit(3);
`;
for (const profile of ['explicit-legacy', 'borrow-default-v1']) {
  for (const mode of ['clean', 'artifact', 'mutate', 'compile-mutate', 'compile-replace', 'compile-chmod', 'reject-touch', 'compile-touch', 'execute-touch', 'execute-mutate', 'adapter-mutate']) {
    test(`${profile}: ${mode}`, () => {
      const root = mkdtempSync(join(tmpdir(), 'atto-harness-output-test-'));
      try {
        const executable = join(root, 'adapter.cjs');
        writeFileSync(executable, adapter, { mode: 0o700 });
        const result = spawnSync(process.execPath, [harness, '--synthetic', profile, executable], {
          encoding: 'utf8', timeout: 20000, env: { ...process.env, TEST_MODE: mode },
        });
        assert.ifError(result.error);
        assert.equal(result.signal, null);
        assert.doesNotMatch(result.stdout, /BORROW_ADMISSION_ACTUAL_PASS|BORROW_ADMISSION_ADAPTER_CONTRACT_ONLY_PASS/);
        if (mode === 'clean') {
          assert.equal(result.status, 0, result.stderr);
          assert.match(result.stdout, /BORROW_ADMISSION_SYNTHETIC_HARNESS_ONLY_PASS/);
          assert(result.stdout.includes(createHash('sha256').update(adapter).digest('hex')));
        } else {
          assert.equal(result.status, 1, result.stderr);
          assert.doesNotMatch(result.stdout, /BORROW_ADMISSION_SYNTHETIC_HARNESS_ONLY_PASS/);
          if (mode === 'adapter-mutate') assert.match(result.stderr, /ADAPTER_IDENTITY_CHANGED/);
          else {
            assert.match(result.stdout, /rejected compile changed source or left case-local output|successful compile changed source identity or bytes|execution changed source identity or bytes/);
            assert.match(result.stderr, /BORROW_ADMISSION_INCOMPLETE/);
          }
        }
      } finally {
        rmSync(root, { recursive: true, force: true });
      }
    });
  }
  test(`${profile}: unverified adapter never attests real compiler`, () => {
    const root = mkdtempSync(join(tmpdir(), 'atto-harness-scope-test-'));
    try {
      const executable=join(root,'adapter.cjs');
      writeFileSync(executable,adapter,{mode:0o700});
      const result=spawnSync(process.execPath,[harness,profile,executable],{
        encoding:'utf8',timeout:20000,env:{...process.env,TEST_MODE:'clean'},
      });
      assert.ifError(result.error);
      assert.equal(result.status,0,result.stderr);
      assert.match(result.stdout,/BORROW_ADMISSION_ADAPTER_CONTRACT_ONLY_PASS/);
      assert.doesNotMatch(result.stdout,/BORROW_ADMISSION_ACTUAL_PASS|BORROW_ADMISSION_SYNTHETIC_HARNESS_ONLY_PASS/);
    } finally { rmSync(root,{recursive:true,force:true}); }
  });
}
