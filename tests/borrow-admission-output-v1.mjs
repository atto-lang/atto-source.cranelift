// Postcondition for the declared per-case output directory. Not a sandbox.
import { lstatSync, readdirSync, readFileSync } from 'node:fs';
import { basename, dirname } from 'node:path';

export function rejectedOutputClean(dir, sourcePath, expectedSource, originalDirectory) {
  try {
    if (dirname(sourcePath) !== dir) return false;
    const directory = lstatSync(dir);
    if (!directory.isDirectory() || directory.dev !== originalDirectory.dev ||
        directory.ino !== originalDirectory.ino) return false;
    const entries = readdirSync(dir);
    if (entries.length !== 1 || entries[0] !== basename(sourcePath)) return false;
    const source = lstatSync(sourcePath);
    const expected = Buffer.from(expectedSource, 'utf8');
    if (!source.isFile() || source.nlink !== 1 || source.size !== expected.length) return false;
    return readFileSync(sourcePath).equals(expected);
  } catch {
    return false;
  }
}
