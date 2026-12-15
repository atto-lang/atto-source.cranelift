import assert from 'node:assert/strict';
import { test } from 'node:test';
import { mkdtempSync, rmSync, writeFileSync, mkdirSync, lstatSync, symlinkSync, linkSync, renameSync, chmodSync, utimesSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { rejectedOutputClean } from './borrow-admission-output-v1.mjs';

for (const [name, change, expected] of [
  ['clean rejection', () => {}, true],
  ['stray executable', (dir) => writeFileSync(join(dir, 'guest.wasm'), 'partial'), false],
  ['hidden artifact', (dir) => writeFileSync(join(dir, '.partial'), 'partial'), false],
  ['nested output', (dir) => mkdirSync(join(dir, 'out')), false],
  ['source overwritten', (_, src) => writeFileSync(src, 'changed'), false],
  ['same-length source overwritten', (_, src) => writeFileSync(src, 'other!'), false],
  ['same bytes, replaced inode', (_, src, root) => { renameSync(src, join(root, 'original-source')); writeFileSync(src, 'source'); }, false],
  ['source touched without byte change', (_, src) => utimesSync(src, 1, 1), false],
  ['same bytes restored with changed timestamp', (_, src) => { writeFileSync(src, 'other!'); writeFileSync(src, 'source'); utimesSync(src, 1, 1); }, false],
  ['source permissions changed', (_, src) => chmodSync(src, 0o400), false],
  ['source removed', (_, src) => rmSync(src), false],
  ['source replaced with symlink', (_, src, root) => { rmSync(src); writeFileSync(join(root, 'other'), 'source'); symlinkSync(join(root, 'other'), src); }, false],
  ['source hardlinked outside case', (_, src, root) => linkSync(src, join(root, 'other')), false],
  ['case directory replaced', (dir, src, root) => { renameSync(dir, join(root, 'original')); mkdirSync(dir); writeFileSync(src, 'source'); }, false],
  ['case directory removed', (dir) => rmSync(dir, { recursive: true }), false],
]) {
  test(name, () => {
    const root = mkdtempSync(join(tmpdir(), 'atto-output-test-'));
    try {
      const dir = join(root, 'case');
      mkdirSync(dir);
      const src = join(dir, 'input.atto');
      writeFileSync(src, 'source');
      const before = lstatSync(dir, { bigint: true });
      const originalSource = lstatSync(src, { bigint: true });
      assert.equal(rejectedOutputClean(dir, src, 'source', lstatSync(dir), lstatSync(src)), false, 'lossy stat is not evidence');
      change(dir, src, root);
      assert.equal(rejectedOutputClean(dir, src, 'source', before, originalSource), expected);
      assert.equal(rejectedOutputClean(dir, src, 'source', before), false, 'missing identity is not evidence');
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
}
