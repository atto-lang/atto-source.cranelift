// Shared oracle, actual emitted host-backed native objects, no simulated compiler.
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdtempSync,writeFileSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {budgets,indices,histories,source,oracle,selfTest} from './growing-array-corpus-v1.mjs';

const census=selfTest(), cli=resolve(process.argv[2]), root=mkdtempSync(join(tmpdir(),'atto-host-array-'));
const run=(cmd,args,encoding='utf8')=>{
 const r=spawnSync(cmd,args,{encoding,timeout:30000});
 assert.ifError(r.error);assert.equal(r.signal,null);return r;
};
const ok=(cmd,args,encoding)=>{const r=run(cmd,args,encoding);assert.equal(r.status,0,String(r.stderr));return r;};
const driver=`#include <stdint.h>
#include <inttypes.h>
#include <stdlib.h>
#include <stdio.h>
#include <string.h>
extern int atto_growing_array_host_run(int64_t,int32_t,void*,uint64_t);
void atto_sequence_print_i64(int64_t v){printf("%" PRId64 "\\n",v);}
int main(int argc,char**argv){
 if(argc!=3)return 99;
 int64_t i=strtoll(argv[1],NULL,10);int32_t b=(int32_t)strtol(argv[2],NULL,10);
 uint64_t cells[33];const uint64_t guard=UINT64_C(0x1287345612873456),dirty=UINT64_C(0xa5a5a5a5a5a5a5a5);
 int first=-1;
 for(int repeat=0;repeat<2;repeat++){
  for(int j=0;j<33;j++)cells[j]=dirty;
  cells[0]=cells[32]=guard;
  int status=atto_growing_array_host_run(i,b,&cells[1],248);
  if(cells[0]!=guard||cells[32]!=guard)return 97;
  for(int j=1;j<=31;j++)if(cells[j]!=(b<8||b>248?dirty:0))return 96;
  if(repeat==0)first=status;else if(first!=status)return 98;
 }
 return first;
}
`;
let calls=0,rejected=0,fixtures=0;
try{
 const src=join(root,'main.atto'),obj=join(root,'guest.o'),bin=join(root,'guest'),cfile=join(root,'driver.c');
 writeFileSync(cfile,driver);
 for(const fixture of histories()){
  writeFileSync(src,source(fixture));
  const bytes=ok(cli,['emit-growing-array-host-backed-v1',src],null).stdout;
  assert.equal(bytes.subarray(0,4).toString('hex'),'7f454c46');writeFileSync(obj,bytes);
  assert.equal(ok('nm',['-u',obj]).stdout.trim(),'U atto_sequence_print_i64');
  assert.match(ok('nm',['-g',obj]).stdout,/ T atto_growing_array_host_run$/m);
  ok('cc',['-std=c11','-O2','-Wall','-Wextra','-Werror',cfile,obj,'-o',bin]);
  for(const b of budgets)for(const i of indices){
   const e=oracle(fixture.ops,i,b),r=run(bin,[String(i),String(b)]);
   assert.equal(r.status,e.status,JSON.stringify({b,i:String(i),fixture:fixtures,stderr:r.stderr}));
   assert.equal(r.stdout,e.stdout.repeat(2));assert.equal(r.stderr,'');calls+=2;
  }
  fixtures++;
 }
 for(const op of ['v.add(true);','let mut Array<int> alias=v;','v.set(0,true);','v.add(9223372036854775808);','v.add(-9223372036854775809);']){
  writeFileSync(src,source({selected:0n,ops:[['size']]}).replace('stdio.println(v.size);',op));
  const r=run(cli,['emit-growing-array-host-backed-v1',src],null);assert.notEqual(r.status,0);assert.equal(r.stdout.length,0);rejected++;
 }
 writeFileSync(src,source({selected:0n,ops:[['size']]}));
 const ordinary=run(cli,['emit-object',src],null);assert.notEqual(ordinary.status,0);assert.equal(ordinary.stdout.length,0);
 assert.equal(fixtures,16);assert.equal(calls,2112);assert.equal(rejected,5);
 console.log('HOST_ARRAY_SHARED_ORACLE_PASS fixtures='+fixtures+' cases='+census.total+' calls='+calls+' rejects='+rejected+' default_reject=1');
 console.log('HOST_ARRAY_ORACLE_CENSUS '+JSON.stringify(census.cases));
}finally{rmSync(root,{recursive:true,force:true});}
