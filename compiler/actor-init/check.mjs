import { readFileSync } from 'node:fs';
import assert from 'node:assert/strict';
import { lower, bind } from './frontend.mjs';

const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8');
const source = read('snapshot.atto');
const plan = lower(source);
assert.deepEqual(
  plan.instances.map((x) => x.args.map((a) => [a.slot, a.value])),
  [
    [
      [1, '2'],
      [0, '40'],
    ],
    [
      [0, '40'],
      [1, '9'],
    ],
  ],
);
for (const line of read('reject.tsv').trimEnd().split('\n')) {
  const [from, to, code] = line.split('\t');
  assert.ok(source.includes(from));
  assert.throws(
    () => lower(source.replaceAll(from, to)),
    (e) => e.message.startsWith(code + ':'),
    line,
  );
}
assert.throws(() => lower(source + ';'));
assert.throws(() => lower(source.replace('seed = 40;', 'seed = 9223372036854775808;')), /E_INIT_TYPE/);
assert.throws(() => lower(source.replace('step = step;', 'step = missing;')), /E_INIT_TYPE/);
assert.throws(() => lower(source.replace('data.seed', 'data.extra')), /E_INIT_UNKNOWN/);
const restart = lower(read('restart.atto'));
const inputs = { seed: '40' };
const captured = bind(restart, inputs);
inputs.seed = '99';
assert.equal(captured.instances[0].args[0].value, '40');
assert.throws(() => bind(restart, {}), /E_INIT_MISSING/);
assert.throws(() => bind(restart, { seed: 42 }), /E_INIT_TYPE/);
assert.throws(() => bind(restart, { seed: '1', extra: '0' }), /E_INIT_UNKNOWN/);
