// Postconditions for declared per-case output directory. Not a sandbox.
// Use exact inode/device numbers and a bounded, non-following descriptor read.
// No guarantee against an adversary with concurrent filesystem/OS authority.
import { constants, lstatSync, fstatSync, openSync, readSync, closeSync, readdirSync } from 'node:fs';
import { basename, dirname } from 'node:path';

const stat = path => lstatSync(path, { bigint: true });
function sameDirectory(now, original) {
  return now.isDirectory() && typeof original?.ino === 'bigint' &&
    now.dev === original.dev && now.ino === original.ino;
}
function sameSource(now, original, size) {
  return now.isFile() && now.nlink === 1n && now.size === BigInt(size) &&
    typeof original?.ino === 'bigint' && typeof original.ctimeNs === 'bigint' &&
    now.dev === original.dev && now.ino === original.ino &&
    now.mode === original.mode && now.mtimeNs === original.mtimeNs &&
    now.ctimeNs === original.ctimeNs;
}
export function sourceIntact(dir, sourcePath, expectedSource, originalDirectory, originalSource) {
  let fd;
  try {
    if (dirname(sourcePath) !== dir || !sameDirectory(stat(dir), originalDirectory)) return false;
    const expected = Buffer.from(expectedSource, 'utf8');
    if (!sameSource(stat(sourcePath), originalSource, expected.length)) return false;
    // No fallback to unsafe path reads when the platform lacks these flags.
    if (!constants.O_NOFOLLOW || !constants.O_NONBLOCK) return false;
    fd = openSync(sourcePath, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
    if (!sameSource(fstatSync(fd, { bigint: true }), originalSource, expected.length)) return false;
    const actual = Buffer.alloc(expected.length + 1);
    let used = 0;
    while (used < actual.length) {
      const n = readSync(fd, actual, used, actual.length - used, used);
      if (n === 0) break;
      used += n;
    }
    return used === expected.length && actual.subarray(0, used).equals(expected) &&
      sameSource(fstatSync(fd, { bigint: true }), originalSource, expected.length) &&
      sameSource(stat(sourcePath), originalSource, expected.length) &&
      sameDirectory(stat(dir), originalDirectory);
  } catch {
    return false;
  } finally {
    if (fd !== undefined) closeSync(fd);
  }
}

export function rejectedOutputClean(dir, sourcePath, expectedSource, originalDirectory, originalSource) {
  try {
    if (!sourceIntact(dir, sourcePath, expectedSource, originalDirectory, originalSource)) return false;
    const entries = readdirSync(dir);
    return entries.length === 1 && entries[0] === basename(sourcePath) &&
      sourceIntact(dir, sourcePath, expectedSource, originalDirectory, originalSource);
  } catch {
    return false;
  }
}
