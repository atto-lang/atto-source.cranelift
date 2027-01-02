import { startup } from './frontend.mjs';

// Compile a single generation. on_start and receive are compiled
// separately by ActorGenerationV1 and run under ScalarActorV1 dispatch.
export function emit(p) {
  if (p.isolated) throw Error('E_UNSUPPORTED: isoactor scheduling');
  const lines = [
    'use orescranelift::actor_scalar_profile_v1::{ActorGenerationV1,ScalarActorV1};',
    'fn main() -> Result<(),String> {',
  ];
  const expr = startup(
    p,
    (k) => 'data.slot' + k,
    (op, a, b) => a + ' ' + op + ' ' + b,
  );
  const update = p.counter ? 'self.handle_state(critical-write |s| -> { s.total = s.total + mail.value; });' : '';
  const schema = p.fields.map((_, k) => 'int slot' + k + ';').join(' ');
  const guest =
    'define actor Child as init { ' +
    schema +
    ' } state { let int total; } on_start(): void { const data=self.take_init(); self.handle_state(critical-write |s| -> { s.total = ' +
    expr +
    '; }); return; } receive(ActorMail<int> mail): void { ' +
    update +
    ' self.send(self.handle_state(critical-read |s| -> s.total)); return; } end';
  lines.push('let code=ActorGenerationV1::compile_jit(' + JSON.stringify(guest) + ')?;');
  for (const [i, { args }] of p.instances.entries()) {
    const pairs = [];
    for (const a of args) {
      pairs.push('("slot' + a.slot + '",' + a.value + 'i64)');
      if (a.trace) lines.push('print!("' + a.value + '");');
    }
    if (p.guard && args.find((a) => a.slot === p.guard.slot).value === p.guard.excluded)
      lines.push('return Err("E_INIT_FAILURE".into());');
    lines.push(
      'let inputs' + i + '=[' + pairs.join(',') + '];',
      'let mut a' + i + '=ScalarActorV1::spawn_with_init(code.clone(),&inputs' + i + ')?;',
    );
  }
  if (p.counter)
    lines.push(
      'let mut restarts=0;for line in std::io::stdin().lines(){',
      ' let n:i64=line.unwrap().parse().unwrap();',
      ' if n==0 { a0.retire(); if restarts==16 {return Err("E_RESTART_LIMIT".into());} restarts+=1; a0=ScalarActorV1::spawn_with_init(code.clone(),&inputs0)?; continue; }',
      ' a0.send(n)?; a0.dispatch_next()?; println!("{}",a0.take_output().unwrap());',
      '}',
    );
  else {
    for (const i of p.instances.keys()) lines.push('a' + i + '.send(0)?;');
    for (const i of p.instances.keys())
      lines.push(
        'a' + i + '.dispatch_next()?;let r' + i + '=a' + i + '.take_output().unwrap();a' + i + '.retire();',
      );
    for (const w of p.writes)
      lines.push('print!("{}",' + (typeof w === 'string' ? JSON.stringify(w) : 'r' + w) + ');');
  }
  lines.push('Ok(())}');
  return lines.join('\n');
}
