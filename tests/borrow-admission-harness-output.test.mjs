// Synthetic subprocess contract tests; no compiler or guest evidence.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, writeFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const harness = fileURLToPath(new URL('./borrow-admission-executable-v1.mjs', import.meta.url));
const adapter = `#!/usr/bin/env node
const fs = require('node:fs');
const path = require('node:path');
const [phase, source] = process.argv.slice(2);
if (path.dirname(source) !== process.cwd()) process.exit(3);
const negative = /^(explicit-readonly-write|inferred-writer-bare-call)\\./.test(path.basename(source));
if (phase === 'compile') {
  if (negative) {
    if (process.env.TEST_MODE === 'artifact') fs.writeFileSync('guest.wasm', 'partial');
    if (process.env.TEST_MODE === 'mutate') fs.writeFileSync(source, 'changed');
    console.error('E_MUTABILITY: cannot mutate read-only binding');
    process.exit(1);
  }
  fs.writeFileSync('synthetic-only', 'compiled');
  process.exit(0);
}
if (phase === 'execute' && !negative && fs.readFileSync('synthetic-only', 'utf8') === 'compiled') process.exit(42);
process.exit(3);
`;
for (const profile of ['explicit-legacy', 'borrow-default-v1']) {
  for (const mode of ['clean', 'artifact', 'mutate']) {
    test(`${profile}: ${mode}`, () => {
      const root = mkdtempSync(join(tmpdir(), 'atto-harness-output-test-'));
      try {
        const executable = join(root, 'adapter.cjs');
        writeFileSync(executable, adapter, { mode: 0o700 });
        const result = spawnSync(process.execPath, [harness, profile, executable], {
          encoding: 'utf8', timeout: 20000, env: { ...process.env, TEST_MODE: mode },
        });
        assert.ifError(result.error);
        assert.equal(result.signal, null);
        if (mode === 'clean') {
          assert.equal(result.status, 0, result.stderr);
          assert.match(result.stdout, /BORROW_ADMISSION_ACTUAL_PASS/);
        } else {
          assert.equal(result.status, 1, result.stderr);
          assert.doesNotMatch(result.stdout, /BORROW_ADMISSION_ACTUAL_PASS/);
          assert.match(result.stdout, /rejected compile changed source or left case-local output/);
          assert.match(result.stderr, /BORROW_ADMISSION_INCOMPLETE/);
        }
      } finally {
        rmSync(root, { recursive: true, force: true });
      }
    });
  }
}
