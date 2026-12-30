// Build-time entry point. Only publish output after validation and lowering.
import { readFileSync, writeFileSync } from 'node:fs';
import { lower, bind } from './frontend.mjs';
import { emit } from './emit.mjs';

const [input, output, values, ...extra] = process.argv.slice(2);
if (!input || !output || extra.length) throw Error('expected INPUT.atto OUTPUT [SUPERVISOR.json]');
const plan = bind(
  lower(readFileSync(input, 'utf8')),
  values === undefined ? undefined : JSON.parse(readFileSync(values, 'utf8')),
);
writeFileSync(output, emit(plan), { flag: 'wx' });
