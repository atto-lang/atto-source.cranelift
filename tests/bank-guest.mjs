// Adapter for the atto-source.js crash harness. No fallback compiler.
import {execFileSync,spawnSync} from 'node:child_process';
import {writeFileSync} from 'node:fs';
import {join,resolve} from 'node:path';
import assert from 'node:assert/strict';

export function build(dir) {
  const cli = resolve(process.env.ATTO_CRANELIFT_COMPILER || 'target/debug/orescranelift');
  const emit = path=>spawnSync(cli,['emit-durable-counter-object',path],
    {timeout:10000,maxBuffer:1<<20});
  writeFileSync(join(dir,'driver.c'),`
#include <stdint.h>
#include <inttypes.h>
#include <stdio.h>
extern int64_t atto_durable_transition_v1(int64_t,int64_t,int64_t);
int main(void) {
    int64_t s,op,d;
    if (scanf("%" SCNd64 " %" SCNd64 " %" SCNd64,&s,&op,&d)!=3) return 2;
    printf("%" PRId64 "\\n",atto_durable_transition_v1(s,op,d));
    return 0;
}
`);
  for (const field of ['count','balance']) {
    const file = join(dir,field);
    const bad = emit(file+'.invalid.atto');
    assert.ifError(bad.error);
    assert.equal(bad.status,1);
    assert.equal(bad.stdout.length,0);
    assert.match(bad.stderr.toString(),/\S/);
    const result = emit(file+'.atto');
    assert.ifError(result.error);
    assert.equal(result.status,0,result.stderr.toString());
    assert.ok(result.stdout.length);
    writeFileSync(file+'.o',result.stdout);
    execFileSync(process.env.CC||'cc',[join(dir,'driver.c'),file+'.o','-o',file],{timeout:10000});
  }
}

export function load(dir,field) {
  return (...words)=>{
    if (words.length!==3 || words.some(x=>typeof x!=='bigint'||BigInt.asIntN(64,x)!==x))
      throw new TypeError('expected three signed i64 BigInts');
    const output = execFileSync(join(dir,field),[],{
      input:words.join(' ')+'\n',encoding:'utf8',timeout:2000
    }).trim();
    assert.match(output,/^-?[0-9]+$/);
    return BigInt(output);
  };
}
