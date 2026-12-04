import assert from 'node:assert/strict';

// Bounded reference for a single execution frame: one to three registration slots,
// two captures per registration, up to six fresh identities. Not an implementation
// refinement, guest execution, scheduler proof or physical allocation proof.
let CAP = 1, IDS = 6;
const initial = { next: 1, stack: [], pending: null, retired: [], closed: false };
const actions = ['begin', 'capture', 'commit', 'abort', 'pop', 'close'];
function step(s, a, mutation = '') {
  const n = { ...s, stack: [...s.stack], retired: [...s.retired],
    pending: s.pending && { ...s.pending } };
  if (a === 'begin' && (!n.closed || mutation === 'beginClosed') && !n.pending && n.next <= IDS &&
      (n.stack.length < CAP || mutation === 'ignoreCapacity')) {
    n.pending = { id: mutation === 'reuseIdentity' && n.next > 1 ? n.next++ - 1 : n.next++, captures: 0 };
  } else if (a === 'capture' && n.pending && n.pending.captures < 2) {
    n.pending.captures++;
  } else if (a === 'commit' && n.pending &&
      (n.pending.captures === 2 || mutation === 'earlyPublish')) {
    n.stack.push(n.pending.id);
    n.pending = null;
  } else if (a === 'abort' && n.pending) {
    n.retired.push(n.pending.id);
    n.pending = null;
    if (mutation === 'abortDropsPrior') n.stack.pop();
  } else if (a === 'pop' && !n.pending && n.stack.length) {
    n.retired.push(mutation === 'fifo' ? n.stack.shift() : n.stack.pop());
  } else if (a === 'close' && !n.pending &&
      (!n.stack.length || mutation === 'closeLive')) {
    n.closed = true;
  }
  return n;
}
function violation(s, a, n) {
  const ids = [...n.stack, ...n.retired, ...(n.pending ? [n.pending.id] : [])];
  if (n.stack.length + Number(!!n.pending) > CAP) return 'frame capacity';
  if (new Set(ids).size !== ids.length || ids.length !== n.next - 1 ||
      ids.some(id => id < 1 || id >= n.next)) return 'identity conservation';
  if (n.closed && (n.pending || n.stack.length)) return 'close with live slots';
  if (s.closed && JSON.stringify(s) !== JSON.stringify(n)) return 'closed frame mutated';
  if (n.stack.length > s.stack.length &&
      (a !== 'commit' || s.pending?.captures !== 2 || n.stack.at(-1) !== s.pending.id))
    return 'partial publication';
  if (a === 'abort' && s.pending && JSON.stringify(n.stack) !== JSON.stringify(s.stack))
    return 'rollback changed prior handlers';
  if (a === 'pop' && !s.pending && s.stack.length &&
      (n.retired.at(-1) !== s.stack.at(-1) ||
       JSON.stringify(n.stack) !== JSON.stringify(s.stack.slice(0, -1)))) return 'non-LIFO cleanup';
  return '';
}
function explore(mutation = '') {
  const key = s => JSON.stringify(s);
  const queue = [{ s: initial, trace: [] }], seen = new Set([key(initial)]);
  let transitions = 0, full = 0, closed = 0, rollback = 0, published = 0;
  for (let i = 0; i < queue.length; i++) {
    const { s, trace } = queue[i];
    if (s.stack.length + Number(!!s.pending) === CAP) full++;
    if (s.closed) closed++;
    for (const a of actions) {
      const n = step(s, a, mutation); transitions++;
      const why = violation(s, a, n);
      if (why) return { why, trace: [...trace, a] };
      if (a === 'abort' && s.pending && s.stack.length) rollback++;
      if (n.stack.length > s.stack.length) published++;
      if (!seen.has(key(n))) { seen.add(key(n)); queue.push({ s: n, trace: [...trace, a] }); }
    }
  }
  return { states: seen.size, transitions, full, closed, rollback, published };
}
const profiles = [];
for (CAP = 1; CAP <= 3; CAP++) {
  const r = explore();
  assert.ok(!r.why && r.full && r.closed && r.published && (CAP === 1 || r.rollback));
  profiles.push({ capacity: CAP, ...r });
}
CAP = 3;
const mutations = {};
for (const m of ['ignoreCapacity', 'earlyPublish', 'abortDropsPrior', 'fifo', 'closeLive', 'beginClosed', 'reuseIdentity']) {
  mutations[m] = explore(m);
  assert.ok(mutations[m].why && mutations[m].trace.length, `undetected mutation ${m}`);
}
console.log(JSON.stringify({ profiles, mutations }));
