import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdtempSync,writeFileSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
const cli=resolve(process.env.ATTO_CRANELIFT_COMPILER||'target/debug/orescranelift');
const dir=mkdtempSync(join(tmpdir(),'atto-cranelift-durable-'));
const source='define durable actor Counter as state count: int = 0; receive(ActorMail<int> mail) -> void { self.handle_state(critical-write |s| -> { s.count = s.count + mail.value; }); } end';
function run(bin,args,input){
  const r=spawnSync(bin,args,{cwd:dir,input,encoding:undefined,timeout:60000,maxBuffer:1<<20});
  assert.equal(r.error,undefined);return r;
}
function emit(text,ok=true){
  writeFileSync(join(dir,'counter.atto'),text);
  const r=run(cli,['emit-durable-counter-object','counter.atto']);
  assert.equal(r.status,ok?0:1,r.stderr);
  if(!ok){assert.equal(r.stdout.length,0);assert.ok(r.stderr.toString().trim());return r.stderr.toString();}
  return r.stdout;
}
try{
  const object=emit(source);assert.deepEqual(object,emit(source));
  const schema='define durable actor Counter as state { let int count: 0; let int limit: 1000; } end';
  const previous='define durable actor Counter as state count: int = 0; state limit: int = 1000; end';
  function codec(text,ok=true){
    const input=join(dir,'schema.atto');
    writeFileSync(input,text);
    const r=run(cli,['emit-durable-scalar-object',input]);
    assert.equal(r.status,ok?0:1,r.stderr);
    if(!ok){assert.equal(r.stdout.length,0);assert.ok(r.stderr.toString().trim());}
    return r.stdout;
  }
  assert.deepEqual(codec(schema),codec(previous));
  for(const bad of [schema.replace('limit','count'),schema.replace('1000','9223372036854775808'),
    schema.replace('}',''),schema.replace('1000','load()')])codec(bad,false);
  const canonical=`define durable actor Counter as
  state {
    let int count: 0;
  }
  receive(ActorMail<int> mail): void using state.write {
    self.handle_state(critical-write |s| -> { set s.count += mail.value; });
  }
end`;
  const expanded=canonical.replace('+=','<- s.count +');
  for(const text of [canonical,expanded])assert.deepEqual(object,emit(text));
  for(const bad of [
    canonical.replace(' using state.write',''),canonical.replace('state.write','state.read'),
    canonical.replace('): void',') -> void'),canonical.replace('set ', ''),
    canonical.replace('+=','+ ='),expanded.replace('<-','< -'),
    canonical.replace('critical-write','critical-read'),canonical.replace('s.count','self.count'),
    expanded.replace('s.count +','s.balance +'),canonical.replace('+=','= s.count +'),
  ])emit(bad,false);
  assert.deepEqual(object,emit(source.replaceAll('mail','event')));
  assert.notDeepEqual(object,emit(source.replaceAll('count','balance')));
  const block=source.replace('state count: int = 0;', 'state { let int count = 0; }');
  assert.deepEqual(object,emit(block));
  assert.deepEqual(emit(source.replaceAll('count','balance')),emit(block.replaceAll('count','balance')));
  assert.match(emit(block.replaceAll('s.count','self.count'),false),/E_SEALED/);
  for(const bad of [
    block.replace('let int','int'),block.replace('let int','let bool'),
    block.replace('count = 0','count: int = 0'),block.replace('0; }','0;'),
    block.replace('0; }','0; let int balance = 0; }'),block.replace('0; }','1; }'),
    source.replace('durable actor','actor'),source.replace('durable actor','persistent actor'),
    source.replace('= 0;','= 1;'),source.replace('state count','pub state count'),
    source.replace('s.count + mail.value','s.count - mail.value'),
    source.replace('mail.value','9'),source.replace('ActorMail<int>','ActorMail<bool>'),
    source.replace('s.count =','s.unknown ='),source.replace('receive(','pub receive('),
    source.replace('+ mail.value;','+ mail.value; s.count = 0;'),
    source.replace('critical-write','critical-read'),source.replaceAll('s.count','mail.count'),
    source.replace('|s|','|mail|'),source.replace('|s|','|other|'),
    source+' pub fnc main()->int {return 0;}',source+'//\u0000',
    source.replaceAll('count','self'),source.replace('durable','"durable"'),
    source+' /* comment */',source.replace('= 0;','= 00;')
  ])emit(bad,false);
  // Every actor reaches its state through handle_state, durable ones included.
  const guarded='self.handle_state(critical-write |s| -> { s.count = s.count + mail.value; });';
  assert.ok(source.includes(guarded));
  for(const direct of ['self.count = self.count + mail.value;',guarded+' self.count = 0;',guarded.replace('= s.count','= self.count')])
    assert.match(emit(source.replace(guarded,direct),false),/E_SEALED/);
  assert.deepEqual(object,emit(source.replace('self.handle_state','handle_state').replaceAll('s.count','state_.count').replace('|s|','|state_|')));
  assert.deepEqual(object.subarray(0,4),Buffer.from([127,69,76,70]));
  writeFileSync(join(dir,'guest.o'),object);
  writeFileSync(join(dir,'driver.c'),`#include <stdint.h>
#include <stdio.h>
#include <inttypes.h>
extern int64_t atto_durable_transition_v1(int64_t,int64_t,int64_t);
extern const unsigned char atto_durable_descriptor_v1[53];
int main(void){
  const unsigned char* p=atto_durable_descriptor_v1;
  uint64_t n=53;
  for(uint64_t i=0;i<n;i++)printf("%02x",(unsigned)p[i]);
  puts("");
  int64_t s,o,d;
  while(scanf("%" SCNd64 " %" SCNd64 " %" SCNd64,&s,&o,&d)==3)
    printf("%" PRId64 "\\n",atto_durable_transition_v1(s,o,d));
  return feof(stdin)?0:3;
}
`);
  const build=run(process.env.CC||'cc',['-O2','guest.o','driver.c','-o','guest']);
  assert.equal(build.status,0,build.stderr);
  const vectors=[],expected=[];
  function add(s,o,d){
    vectors.push([s,o,d]);
    expected.push(s<0n||s>1000000000n?-1n:o===2n?(d===0n?s:-1n):o!==1n||d<=0n||d>1000000000n||s+d>1000000000n?-1n:s+d);
  }
  for(let i=0n;i<100n;i++)add(i,1n,1n);
  for(const s of [-1n,0n,100n,999999999n,1000000000n,1000000001n])
    for(const o of [0n,1n,2n,3n])
      for(const d of [-1n,0n,1n,42n,1000000000n,1000000001n])add(s,o,d);
  const g=run(join(dir,'guest'),[],vectors.map(v=>v.join(' ')).join('\n')+'\n');
  assert.equal(g.status,0,g.stderr);assert.equal(g.stderr.length,0);
  const [hex,...values]=g.stdout.toString().trim().split('\n');
  assert.equal(hex,'0107436f756e74657205636f756e7401244154544f53543031013782cc560597ec4601000100000000000000002b35b70ef92e387a');
  assert.equal(values.length,244);assert.deepEqual(values.map(BigInt),expected);
  console.log('CRANELIFT_NATIVE_OBJECT_DURABLE_SCHEMA_AND_244_TRANSITIONS_PASS');
}finally{rmSync(dir,{recursive:true,force:true});}
