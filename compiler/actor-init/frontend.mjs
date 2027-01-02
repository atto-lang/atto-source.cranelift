// Closed scalar actor profile. Caller locals are statically known. Preserve
// startup arithmetic for the guest, including failure at initialization.
function fail(code, detail) {
  throw new SyntaxError(code + ': ' + detail);
}
export function lower(source) {
  if (typeof source !== 'string' || source.length > 65536) fail('E_LIMIT', 'source');
  const tokens = [];
  const lex =
    /\s+|\/\/[^\r\n]*|\/\*[\s\S]*?\*\/|[a-zA-Z_]\w*|[0-9]+|"[A-Za-z0-9 |_-]*"|==|!=|[\[\],{}();.:=+\-<>/]/gy;
  for (let p = 0; p < source.length;) {
    const t = lex.exec(source)?.[0];
    if (!t) fail('E_SYNTAX', 'invalid token at ' + p);
    if (!/^\s|^\/[/*]/.test(t)) tokens.push(t);
    p += t.length;
  }
  let i = 0;
  const eat = (t) => tokens[i] === t && ++i > 0;
  function need(sequence, code = 'E_SYNTAX') {
    for (const t of sequence.split(' ')) if (!eat(t)) fail(code, 'expected ' + t + ' at token ' + i);
  }
  function id() {
    const t = tokens[i++];
    if (
      !t ||
      !/^[A-Za-z_]\w*$/.test(t) ||
      /^(self|val|let|pub|true|false|return|const|spawn|await|end|define|int|void|actor|isoactor|as|routine|fnc)$/.test(
        t,
      )
    )
      fail('E_SYNTAX', 'identifier at token ' + (i - 1));
    return t;
  }
  function number() {
    const neg = eat('-'),
      token = tokens[i++];
    if (!token || !/^\d{1,19}$/.test(token)) fail('E_INIT_TYPE', 'expected int');
    const n = BigInt(token) * (neg ? -1n : 1n);
    if (BigInt.asIntN(64, n) !== n) fail('E_INIT_TYPE', 'integer overflow');
    return String(n);
  }
  need('define');
  const isolated = eat('isoactor');
  if (!isolated) need('actor');
  const actor = id();
  need('as init {');
  const fields = new Map();
  while (!eat('}')) {
    need('int', 'E_INIT_TYPE');
    const key = id();
    if (fields.has(key)) fail('E_INIT_DUPLICATE', key);
    if (fields.size >= 256) fail('E_LIMIT', 'schema');
    fields.set(key, fields.size);
    need(';');
  }
  if (!fields.size) fail('E_INIT_SCHEMA', 'empty schema');
  need('let int');
  const state = id();
  need(';');
  if (tokens.filter((t, j) => t === 'take_init' && tokens[j + 1] === '(').length !== 1)
    fail('E_INIT_TAKE', 'expected one take');
  need('on_start ( ) : void {', 'E_INIT_TAKE');
  if (!eat('const') && !eat('val')) fail('E_INIT_TAKE', 'immutable binding required');
  const binding = id();
  need('= self . take_init ( ) ;', 'E_INIT_TAKE');
  const conditional = eat('if');
  function projection() {
    need(binding + ' .');
    const k = id();
    if (!fields.has(k)) fail('E_INIT_UNKNOWN', k);
    return fields.get(k);
  }
  let guard = null;
  if (conditional) {
    const slot = projection();
    need('!=');
    guard = { slot, excluded: number() };
    need('; do');
  }
  need('self . ' + state + ' =');
  const expression = [];
  let op = '+';
  do {
    if (expression.length >= 64) fail('E_LIMIT', 'startup expression');
    expression.push({ op, slot: projection() });
    op = tokens[i];
  } while (eat('+') || eat('-'));
  need(';');
  if (conditional) need('fi');
  need('return ; } receive ( ActorMail <');
  const counter = eat('int');
  if (!counter) need('String');
  need('>');
  const mail = id();
  need(') : void {');
  const field = 'self . ' + state;
  if (counter) {
    // Admit the explicit faulting counter operation only as a whole.
    need('if ' + mail + ' . value == 0 ; do ' + field + ' = ' + field + ' / ' + mail + ' . value ; fi');
    need(field + ' = ' + field + ' + ' + mail + ' . value ;');
  }
  need('self . send ( ' + field + ' ) ;');
  if (!counter) need('self . end ( ) ;');
  need('return ; } end');
  const schema = { actor, isolated, fields: [...fields.keys()], expression, guard, counter };
  if (counter) {
    need('pub routine main ( ) : void { return ; }');
    if (i !== tokens.length) fail('E_SYNTAX', 'trailing source');
    return schema; // independently linked, host-supervised actor
  }
  let marker;
  if (eat('fnc')) {
    marker = id();
    need('( int');
    const param = id();
    need(') : int { stdio . stdout . write ( ' + param + ' ) ; return ' + param + ' ; }');
  }
  need('pub async routine main ( ) : void {');
  const locals = new Map(),
    names = new Set(),
    instances = [],
    writes = [];
  function declare(name) {
    if (names.has(name) || name === marker) fail('E_DUPLICATE', name);
    names.add(name);
  }
  function scalar() {
    if (locals.has(tokens[i])) return locals.get(tokens[i++]);
    return number();
  }
  while (tokens[i] !== 'await') {
    if (eat('let')) {
      need('int');
      const name = id();
      declare(name);
      need('=');
      locals.set(name, scalar());
    } else if (locals.has(tokens[i])) {
      const name = tokens[i++];
      need('=');
      locals.set(name, scalar());
    } else {
      if (!eat('val')) need('const');
      eat('ActorRef');
      const ref = id();
      declare(ref);
      need('= spawn ' + actor + ' ( )');
      if (!eat('with')) fail('E_INIT_MISSING', ref);
      need('{ init {');
      const args = [],
        seen = new Set();
      while (!eat('}')) {
        const key = id();
        if (seen.has(key)) fail('E_SPAWN_OPTION_DUPLICATE', key);
        if (!fields.has(key)) fail('E_INIT_UNKNOWN', key);
        seen.add(key);
        need('=');
        const trace = !!marker && eat(marker);
        if (trace) need('(');
        const value = scalar();
        if (trace) need(')');
        args.push({ slot: fields.get(key), value, trace });
        need(';');
      }
      need('}');
      if (args.length !== fields.size) fail('E_INIT_MISSING', ref);
      if (instances.length >= 16) fail('E_LIMIT', 'instances');
      instances.push({ ref, args });
    }
    need(';');
  }
  if (!instances.length) fail('E_INIT_MISSING', 'no child');
  for (const { ref } of instances) need('await ' + ref + ' . get_ready ( ) ;');
  for (const { ref } of instances) {
    need(ref + ' . send (');
    if (!/^"[A-Za-z0-9 _|-]*"$/.test(tokens[i++])) fail('E_TYPE', 'expected String mail');
    need(') ;');
  }
  const replies = new Map();
  for (const [idx, { ref }] of instances.entries()) {
    need('val');
    const result = id();
    declare(result);
    need('= ( await ' + ref + ' . outputs . next ( ) ) . value . unwrap ( ) ;');
    replies.set(result, idx);
  }
  while (eat('stdio')) {
    need('. stdout . write (');
    if (replies.has(tokens[i])) {
      writes.push(replies.get(tokens[i++]));
      need('. value');
    } else if (/^"[A-Za-z0-9 _|-]*"$/.test(tokens[i])) writes.push(tokens[i++].slice(1, -1));
    else fail('E_TYPE', 'expected reply or literal');
    need(') ;');
  }
  for (const { ref } of instances) need('await ' + ref + ' . get_done ( ) ;');
  need('return ; }');
  if (i !== tokens.length) fail('E_SYNTAX', 'trailing source');
  return { ...schema, instances, writes };
}

// Use only checked numeric operands and compiler-generated indices in code.
export function startup(plan, project, combine) {
  let out = project(plan.expression[0].slot);
  for (const { op, slot } of plan.expression.slice(1)) out = combine(op, out, project(slot));
  return out;
}

// An external supervisor supplies typed inputs, never code. Its snapshot is
// distinct from the per-incarnation startup slot. No untyped defaults.
export function bind(plan, supplied) {
  if (!plan.counter) {
    if (supplied !== undefined) fail('E_INIT_SCHEMA', 'standalone main');
    return plan;
  }
  if (!supplied || typeof supplied !== 'object' || Array.isArray(supplied))
    fail('E_INIT_MISSING', 'supervisor bindings');
  const args = Object.entries(supplied).map(([name, text]) => {
    const slot = plan.fields.indexOf(name);
    if (slot < 0) fail('E_INIT_UNKNOWN', name);
    if (
      typeof text !== 'string' ||
      !/^-?\d{1,19}$/.test(text) ||
      BigInt.asIntN(64, BigInt(text)) !== BigInt(text)
    )
      fail('E_INIT_TYPE', name);
    return { slot, value: String(BigInt(text)), trace: false };
  });
  if (args.length !== plan.fields.length) fail('E_INIT_MISSING', 'supervisor bindings');
  return { ...plan, instances: [{ args }], writes: [] };
}
