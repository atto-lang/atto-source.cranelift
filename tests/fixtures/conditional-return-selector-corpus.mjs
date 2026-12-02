// Canonical signed scalar selector cases; test targets, not backend receipts.
const MIN = -(1n << 63n), MAX = (1n << 63n) - 1n;
const FALLBACK = -999999n, MISS = 987654321n;
export function selectorCases() {
  const cases = [];
  const pool = [MIN, MAX, 0n, -1n, 1n, ...Array.from({length: 59}, (_, i) => BigInt(i + 2) * (i % 2 ? -1n : 1n))];
  for (let n = 1; n <= 64; n++) {
    const keys = pool.slice(0, n);
    // Deliberately non-sorted input, rotating source order without changing membership.
    const rotation = Math.floor(n / 3);
    const ordered = keys.slice(rotation).concat(keys.slice(0, rotation)).reverse();
    const selector = '[' + ordered.join(',') + ']';
    const probes = new Set([keys[0], keys[n - 1], keys[Math.floor(n / 2)], MISS, 0n]);
    let i = 0;
    for (const value of probes) {
      const marker = i % 2 ? 'return?=' : '^?=';
      cases.push({id: `length-${n}-probe-${i++}`, source: `fnc choose(int candidate): int { ${marker}${selector} candidate; return ${FALLBACK}; }\npub fnc main(): int { return choose(${value}); }\n`, expect: 'accept', expectedReturn: String(keys.includes(value) ? value : FALLBACK)});
    }
  }
  for (const [id, selector] of [['empty', '[]'], ['duplicate', '[0,0]'], ['mixed', '[1,true]'], ['too-many', '[' + Array.from({length:65}, (_, i) => i).join(',') + ']']]) {
    cases.push({id, source: `pub fnc main(): int { ^?=${selector} 1; return 42; }\n`, expect: 'reject'});
  }
  return cases;
}
