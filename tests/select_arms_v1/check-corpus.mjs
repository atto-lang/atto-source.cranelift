// Runs the shared corpus through one compiler.
//   node check-corpus.mjs COMMAND [ARGS...]
// Every case is written to a file and the command is called with its path last.
//   result N  the command prints N and exits 0
//   fault     the command fails and prints nothing on stdout
//   reject    the command fails, prints nothing on stdout, and stderr holds the
//             exact diagnostic
import {spawn} from 'node:child_process';
import {mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync} from 'node:fs';
import {availableParallelism, tmpdir} from 'node:os';
import {join} from 'node:path';

export function loadCorpus(file = new URL('corpus.txt', import.meta.url)) {
  const cases = readFileSync(file, 'utf8').split(/^=== /m).slice(1).map(record => {
    const m = /^(.+)\n--- (\w+) (.+)\n([^]*)^--- output\n([^]*)$/m.exec(record);
    if (!m) throw Error(`bad corpus record: ${record.slice(0, 80)}`);
    const [, name, kind, detail, source, output] = m;
    return {name, kind, detail, source, output};
  });
  if (cases.length < 100) throw Error('the corpus is truncated');
  return cases;
}

function run(command, args) {
  return new Promise(resolve => {
    const child = spawn(command, args, {timeout: 120000});
    let stdout = '', stderr = '';
    child.stdout.on('data', d => stdout += d);
    child.stderr.on('data', d => stderr += d);
    child.on('error', e => resolve({status: null, stdout, stderr: `${e}`, missing: true}));
    child.on('close', (status, signal) => resolve({status, signal, stdout, stderr}));
  });
}

function problem(c, r) {
  if (r.missing) return 'cannot start the command';
  if (c.kind === 'result')
    return r.status === 0 && r.stdout.trim() === c.detail ? null : `expected ${c.detail}`;
  if (r.status === 0) return 'expected a failure';
  if (r.stdout !== '') return 'a failure wrote to stdout';
  if (c.kind === 'reject' && !r.stderr.includes(c.output.trim())) return `expected ${c.output.trim()}`;
  if (c.kind === 'fault' && r.stderr.includes('E_SELECT_ARMS_')) return 'expected a runtime fault';
  return null;
}

if (process.argv[1]?.endsWith('check-corpus.mjs')) {
  const [command, ...args] = process.argv.slice(2);
  if (!command) throw Error('usage: node check-corpus.mjs COMMAND [ARGS...]');
  const cases = loadCorpus(), dir = mkdtempSync(join(realpathSync(tmpdir()), 'select-arms-')), tally = {};
  let next = 0, failed = 0;
  const worker = async () => {
    while (next < cases.length) {
      const c = cases[next++], file = join(dir, `${c.name}.atto`);
      writeFileSync(file, c.source);
      const r = await run(command, [...args, file]), bad = problem(c, r);
      tally[c.kind] = (tally[c.kind] ?? 0) + 1;
      if (bad) {
        if (++failed <= 5) console.error(`FAIL ${c.name}: ${bad}\n  status ${r.status ?? r.signal} stdout ${r.stdout.slice(0, 200)}\n  stderr ${r.stderr.slice(0, 400)}`);
      }
    }
  };
  await Promise.all(Array.from({length: Math.min(8, availableParallelism())}, worker));
  rmSync(dir, {recursive: true});
  console.log(`select arms: ${cases.length - failed}/${cases.length} cases pass ${JSON.stringify(tally)}`);
  process.exitCode = failed ? 1 : 0;
}
