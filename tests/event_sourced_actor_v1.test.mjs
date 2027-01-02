// Compiles the same event-sourced actors with this compiler and with atto-llvm, and checks
// that they compute the same results and can take over each other's files.
//   ATTO_LLVM_SOURCE=path/to/atto-source.llvm ATTO_LLVM=path/to/atto-llvm \
//   ATTO_CRANELIFT=path/to/orescranelift node --test tests/event_sourced_actor_v1.test.mjs
// ES_ACTORS=dense,bank compares only these actors. macOS needs minutes for all of them,
// because it scans each new library.
import {after, test} from 'node:test';
import assert from 'node:assert/strict';
import {execFile, spawn} from 'node:child_process';
import {mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createInterface} from 'node:readline';
import {promisify} from 'node:util';

const run = promisify(execFile);
const here = new URL('.', import.meta.url).pathname;
const llvm = process.env.ATTO_LLVM_SOURCE;
assert(llvm && process.env.ATTO_LLVM && process.env.ATTO_CRANELIFT, 'set ATTO_LLVM_SOURCE, ATTO_LLVM and ATTO_CRANELIFT');
const cxx = process.env.CXX ?? 'clang++';
const flags = ['-std=c++17', '-O1', '-g', '-Wall', '-Wextra', '-Werror', '-pedantic', '-Wno-override-module',
  `-I${join(llvm, 'src/main/cpp/oreslang/runtime')}`];
const sanitize = process.env.ES_SANITIZE ? [`-fsanitize=${process.env.ES_SANITIZE}`] : [];
// The compiler refuses a source path that goes through a symbolic link.
const dir = realpathSync(mkdtempSync(join(tmpdir(), 'atto-event-sourced-')));
after(() => rmSync(dir, {recursive: true, force: true}));
const fixture = name => readFileSync(join(llvm, 'tests/fixtures/event-sourced-actor-v1', name), 'utf8');
const compilers = [[process.env.ATTO_LLVM, '.ll'], [process.env.ATTO_CRANELIFT, '.o']];

/// Compiles with both, and returns their files.
async function compile(name, source) {
  const atto = join(dir, `${name}.atto`);
  writeFileSync(atto, source);
  return Promise.all(compilers.map(async ([compiler, suffix]) => {
    const out = join(dir, `${name}${suffix}`);
    await run(compiler, ['--event-sourced-actor-v1', atto, '-o', out]);
    return out;
  }));
}

test('both compilers compute the same results', async () => {
  const sources = [['bank', fixture('bank_account.atto')], ['publishing', fixture('publishing_account.atto')],
    ['dense', readFileSync(join(here, 'event_sourced_dense.atto'), 'utf8')]];
  for (const {name, source, java} of JSON.parse(fixture('syntax.json')))
    if (java && !['i_hex', 't_multi'].includes(name)) sources.push([name, source.startsWith('use ') ? source : 'use namespace demo;\n' + source]);
  const only = process.env.ES_ACTORS?.split(',');
  if (only) sources.splice(0, sources.length, ...sources.filter(([name]) => only.includes(name)));
  const host = join(dir, 'differential');
  const built = run(cxx, [...flags, join(here, 'event_sourced_differential.cpp'), '-ldl', '-o', host]);
  built.catch(() => {});
  const queue = [...sources.entries()], lines = [];
  const worker = async () => {
    for (let next; (next = queue.pop());) {
      const [i, [name, source]] = next;
      const libraries = await Promise.all((await compile(name, source)).map(async file => {
        await run(cxx, ['-Wno-override-module', '-O1', '-shared', file, '-o', `${file}.so`]);
        return `${file}.so`;
      }));
      const constants = source.match(/"[^"\\]*"|\b\d+\b/g) ?? [];
      lines[i] = [name, ...libraries, ...new Set(constants.map(text => Buffer.from(text.replaceAll('"', '')).toString('hex')).filter(Boolean))].join(' ');
    }
  };
  await Promise.all([built, worker(), worker(), worker(), worker()]);
  const seed = process.env.ES_SEED ?? String(Math.floor(Math.random() * 2 ** 32));
  const child = spawn(host, [seed, process.env.ES_STEPS ?? '2000'], {stdio: ['pipe', 'pipe', 'inherit']});
  child.stdin.end(lines.join('\n') + '\n');
  const wrong = [], totals = [0, 0, 0, 0];
  let compared = 0;
  for await (const line of createInterface({input: child.stdout})) {
    const counts = /^\S+ (\d+) (\d+) (\d+) (\d+)$/.exec(line)?.slice(1);
    if (!counts) { wrong.push(line); continue; }
    compared++;
    counts.forEach((count, i) => { totals[i] += Number(count); });
  }
  console.log(`seed ${seed}: ${compared} actors gave ${totals[0]} equal results, ${totals[1]} overflows, ${totals[2]} unknown cases, ${totals[3]} refusals`);
  assert.deepEqual(wrong, []);
  assert.equal(compared, sources.length);
  if (!only) assert(sources.length > 100 && totals.every(total => total > 1000));
});

test('owners from the two compilers continue the same file', async () => {
  const object = join(dir, 'host.o'), file = join(dir, 'bank.db');
  const [files] = await Promise.all([compile('shared', fixture('publishing_account.atto')),
    run(cxx, [...flags, ...sanitize, '-c', join(llvm, 'tests/event_sourced_actor_v1_host.cpp'), '-o', object])]);
  const hosts = await Promise.all(files.map(async built => {
    await run(cxx, ['-Wno-override-module', ...sanitize, built, object, '-lsqlite3', '-o', `${built}.host`]);
    return `${built}.host`;
  }));
  const int = n => { const out = Buffer.alloc(8); out.writeBigInt64BE(BigInt(n)); return out; };
  const text = s => { const out = Buffer.alloc(4); out.writeUInt32BE(Buffer.byteLength(s)); return Buffer.concat([out, Buffer.from(s)]); };
  const command = (position, ...fields) => { const out = Buffer.alloc(4); out.writeUInt32BE(position); return Buffer.concat([out, ...fields]).toString('hex'); };
  let version = 0, state;
  for (let turn = 0; turn < 12; turn++) {
    const child = spawn(hosts[turn % 2], [file, 'tenant-a', 'account-42'], {stdio: ['pipe', 'pipe', 'inherit']});
    const exited = new Promise(done => child.on('exit', done));
    const lines = createInterface({input: child.stdout})[Symbol.asyncIterator]();
    const say = async line => { child.stdin.write(line + '\n'); return (await lines.next()).value.split(' '); };
    const ready = (await lines.next()).value.split(' ');
    assert.equal(ready[0], 'ready', ready.join(' '));
    assert.equal(Number(ready[1]), version);
    if (state !== undefined) assert.equal(ready[2], state, 'the next owner has the same state');
    if (turn === 0) await say(`submit open ${command(1, text('zoë'))}`);
    // What the other compiler stored is a duplicate here.
    else assert.deepEqual((await say(`submit deposit-${turn - 1} ${command(2, int(turn + 9))}`)).slice(0, 3), ['COMMITTED', String(version), 'duplicate']);
    const reply = await say(`submit deposit-${turn} ${command(2, int(turn + 10))}`);
    assert.equal(reply[0], 'COMMITTED', reply.join(' '));
    [version, state] = [Number(reply[1]), reply[3]];
    // Half of the owners save the state, and the other compiler must not use it.
    if (turn % 4 < 2) assert.deepEqual(await say('save'), ['saved']);
    if (turn % 3 === 0) child.kill('SIGKILL'); else child.stdin.end();
    await exited;
  }
  // An open, 12 deposits, and the event type, which only the first owner had to store.
  assert.equal(version, 14);
});
