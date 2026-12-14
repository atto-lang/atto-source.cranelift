// Postconditions for declared per-case output directory. Not a sandbox.
import { lstatSync, readdirSync, readFileSync } from 'node:fs';
import { basename, dirname } from 'node:path';

export function sourceIntact(dir, sourcePath, expectedSource, originalDirectory, originalSource) {
  try {
    if (dirname(sourcePath) !== dir) return false;
    const directory = lstatSync(dir);
    if (!directory.isDirectory() || directory.dev !== originalDirectory.dev ||
        directory.ino !== originalDirectory.ino) return false;
    const source = lstatSync(sourcePath);
    const expected = Buffer.from(expectedSource, 'utf8');
    if (!source.isFile() || source.nlink !== 1 || source.size !== expected.length) return false;
    if (!originalSource || source.dev !== originalSource.dev || source.ino !== originalSource.ino ||
        source.mode !== originalSource.mode) return false;
    return readFileSync(sourcePath).equals(expected);
  } catch {
    return false;
  }
}

export function rejectedOutputClean(dir, sourcePath, expectedSource, originalDirectory, originalSource) {
  try {
    if (!sourceIntact(dir, sourcePath, expectedSource, originalDirectory, originalSource)) return false;
    const entries = readdirSync(dir);
    return entries.length === 1 && entries[0] === basename(sourcePath);
  } catch {
    return false;
  }
}
