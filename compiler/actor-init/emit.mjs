import { startup } from './frontend.mjs';

// Specialize only closed input slots. on_start and receive are compiled
// separately by ActorGenerationV1 and run under ScalarActorV1 dispatch.
export function emit(p) {
  if (p.isolated) throw Error('E_UNSUPPORTED: isoactor scheduling');
  const lines = [
    'use orescranelift::actor_scalar_profile_v1::{ActorGenerationV1,ScalarActorV1};',
    'fn main() -> Result<(),String> {',
  ];
  for (const [i, { args }] of p.instances.entries()) {
    const values = [];
    for (const a of args) {
      values[a.slot] = a.value;
      if (a.trace) lines.push('print!("' + a.value + '");');
    }
    if (p.guard && values[p.guard.slot] === p.guard.excluded)
      lines.push('return Err("E_INIT_FAILURE".into());');
    const expr = startup(
      p,
      (k) => '(' + values[k] + ')',
      (op, a, b) => a + ' ' + op + ' ' + b,
    );
    const update = p.counter ? 'self.total = self.total + mail.value;' : '';
    const guest =
      'define actor Child as let int total; on_start(): void { self.total = ' +
      expr +
      '; return; } receive(ActorMail<int> mail): void { ' +
      update +
      ' self.send(self.total); return; } end';
    lines.push(
      'let code' + i + '=ActorGenerationV1::compile(' + JSON.stringify(guest) + ')?;',
      'let mut a' + i + '=ScalarActorV1::spawn(code' + i + '.clone())?;',
    );
  }
  if (p.counter)
    lines.push(
      'for line in std::io::stdin().lines(){',
      ' let n:i64=line.unwrap().parse().unwrap();',
      ' if n==0 { a0.retire(); a0=ScalarActorV1::spawn(code0.clone())?; continue; }',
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
