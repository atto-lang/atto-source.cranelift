// Exact canonical source -> real Cranelift object -> linked native guest.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {spawnSync} from 'node:child_process';
const [compilerArg,cc,corpus]=process.argv.slice(2);
assert.ok(compilerArg&&cc&&corpus);
const compiler=path.resolve(compilerArg),raw=fs.readFileSync(corpus);
const blob=createHash('sha1').update('blob '+raw.length+'\0').update(raw).digest('hex');
assert.equal(blob,'5576bb41898bcad07854216ce9b06f91dc800c76');
const doc=JSON.parse(raw);assert.deepEqual([doc.positive.length,doc.negative.length],[41,3]);
const dir=fs.mkdtempSync(path.join(os.tmpdir(),'atto-clif-stdio-'));
const source=path.join(dir,'shared.atto'),obj=path.join(dir,'guest.o'),host=path.join(dir,'host.c'),exe=path.join(dir,'guest');
const invoke=(cmd,args)=>{
  const r=spawnSync(cmd,args,{maxBuffer:8<<20,timeout:60000});
  assert.ifError(r.error);assert.equal(r.signal,null);return r;
};
let positive=0,negative=0,records=0,failures=0;
try{
  fs.writeFileSync(host,`#include <stdint.h>
#include <stdio.h>
#include <stddef.h>
extern int64_t atto_guest_main(void);
int atto_host_stdout_record(const unsigned char *p,size_t n){
  if(!n)return 1;
  for(size_t i=0;i<n;i++)if(fprintf(stderr,"%02x",(unsigned)p[i])!=2)return 1;
  if(fputc('\\n',stderr)==EOF)return 1;
  return fwrite(p,1,n,stdout)==n?0:1;
}
int main(void){return (int)atto_guest_main();}
`);
  for(const v of doc.positive){
    try{
      fs.writeFileSync(source,v.source,'utf8');
      fs.rmSync(obj,{force:true});fs.rmSync(exe,{force:true});
      const emitted=invoke(compiler,['emit-hosted-stdio-object-v1',source]);
      assert.equal(emitted.status,0,emitted.stderr.toString());
      assert.ok(emitted.stdout.length>0);fs.writeFileSync(obj,emitted.stdout);
      const link=invoke(cc,['-std=c11','-Wall','-Wextra','-Werror','-pedantic',host,obj,'-o',exe]);
      assert.equal(link.status,0,link.stderr.toString());
      const r=invoke(exe,[]);assert.equal(r.status,v.exit_code);
      assert.equal(r.stdout.toString('hex'),v.stdout_utf8_hex);
      assert.equal(r.stderr.toString('ascii'),v.record_utf8_hex.join('\n')+'\n');
      records+=v.record_utf8_hex.length;positive++;
    }catch(e){failures++;console.error('CASE_FAILED',v.id,String(e));}
  }
  for(const v of doc.negative){
    try{
      fs.writeFileSync(source,v.source,'utf8');
      const r=invoke(compiler,['emit-hosted-stdio-object-v1',source]);
      assert.equal(r.status,1);assert.equal(r.stdout.length,0);assert.ok(r.stderr.length>0);
      negative++;
    }catch(e){failures++;console.error('NEGATIVE_FAILED',v.id,String(e));}
  }
  console.log('CRANELIFT_SHARED_STDIO_RECEIPT',JSON.stringify({blob,positive,negative,records,failures,scope:'native linked object, exact provider records, no empty callbacks'}));
  assert.deepEqual([positive,negative,records,failures],[41,3,121,0]);
}finally{fs.rmSync(dir,{recursive:true,force:true});}
