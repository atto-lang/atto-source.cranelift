import test from 'node:test';
import assert from 'node:assert/strict';
import {selectorCases} from './conditional-return-selector-corpus.mjs';

test('generated cases are exact signed decimal source with independent membership oracles', () => {
  const cases = selectorCases(), sizes = new Map();
  assert.equal(new Set(cases.map(c => c.id)).size, cases.length);
  assert.deepEqual(cases, selectorCases());
  for (const c of cases.filter(c => c.expect === 'accept')) {
    const parsed = /(?:\^\?=|return\?=)\[([^\]]+)\] candidate; return (-?\d+);.*\n.*choose\((-?\d+)\)/.exec(c.source);
    assert.ok(parsed, c.id);
    const keys = parsed[1].split(',').map(BigInt);
    const operand = BigInt(parsed[3]), fallback = BigInt(parsed[2]);
    assert.equal(new Set(keys).size, keys.length, c.id);
    for (const x of [...keys, operand, fallback]) assert.equal(BigInt.asIntN(64, x), x);
    const approved = keys.some(k => k === operand);
    assert.equal(c.expectedReturn, (approved ? operand : fallback).toString());
    const info = sizes.get(keys.length) ?? {hit:false, miss:false, zero:false};
    info.hit ||= approved; info.miss ||= !approved; info.zero ||= operand === 0n;
    sizes.set(keys.length, info);
  }
  assert.equal(sizes.size, 64);
  for (let n = 1; n <= 64; n++) assert.deepEqual(sizes.get(n), {hit:true, miss:true, zero:true}, `size ${n}`);
  assert.deepEqual(cases.filter(c => c.expect === 'reject').map(c => c.id), ['empty','duplicate','mixed','too-many']);
  console.log('SELECTOR_CORPUS_SHAPE_PASS accept=' + cases.filter(c => c.expect === 'accept').length + ' reject=4; no compiler executed');
});
