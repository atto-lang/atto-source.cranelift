// Actual AOT guest objects, full i64 result and direct allocation observation.
// No JIT fallback. Allocation observation is link-wrap only; no whole-process claim.
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdtempSync,writeFileSync,readFileSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
const [compilerArg,corpusArg,cxx,...extra]=process.argv.slice(2);
assert.ok(compilerArg&&corpusArg&&cxx&&!extra.length);
const compiler=resolve(compilerArg),{nestedCases,sourceFor}=await import(pathToFileURL(resolve(corpusArg)));
const work=mkdtempSync(join(tmpdir(),'atto-clif-factory-'));
const wraps=['malloc','calloc','realloc','aligned_alloc','posix_memalign','_Znwm','_Znam','_ZnwmSt11align_val_t','_ZnamSt11align_val_t'].map(x=>'-Wl,--wrap='+x);
function run(cmd,args,encoding='utf8'){
 const x=spawnSync(cmd,args,{encoding,timeout:30000,maxBuffer:8*1024*1024});
 assert.ifError(x.error);assert.equal(x.signal,null,cmd);assert.equal(x.status,0,cmd+' '+String(x.stderr));return x.stdout;
}
const source=join(work,'guest.atto'),obj=join(work,'guest.o'),exe=join(work,'guest'),driver=join(work,'driver.cpp'),dobj=join(work,'driver.o'),obs=join(work,'observer.o');
try{
 writeFileSync(driver,`#include <cstdint>
#include <cinttypes>
#include <cstdio>
extern "C" std::int32_t oreslang_scalar_entry(std::int64_t,std::int64_t,std::int64_t,std::int64_t,std::int64_t*);
int atto_guest_entry(){
 std::int64_t value=0x123456789LL;
 auto status=oreslang_scalar_entry(0,0,0,0,&value);
 if(status==1){std::puts("trap");return 0;}
 if(status!=0)return 1;
 std::printf("%" PRId64 "\\n",value);
 return 0;
}
`);
 run(cxx,['-std=c++20','-O2','-c',driver,'-o',dobj]);
 run(cxx,['-std=c++20','-O2','-c','tests/inline-factory/observer.cpp','-o',obs]);
 // A live allocation control must be observed, and a claimed zero rejected.
 const control=join(work,'control.cpp'),controlObj=join(work,'control.o');
 writeFileSync(control,'#include <cstdlib>\n#include <cstdio>\nint atto_guest_entry(){void* p=std::malloc(32);if(!p)return 1;std::free(p);std::puts("control");return 0;}\n');
 run(cxx,['-std=c++20','-O0','-c',control,'-o',controlObj]);
 run(cxx,[obs,controlObj,...wraps,'-o',exe]);
 assert.equal(run(exe,['1']),'control\nDIRECT_ALLOC_CALLS=1\n');
 const negative=spawnSync(exe,['0'],{encoding:'utf8',timeout:30000});assert.ifError(negative.error);assert.equal(negative.signal,null);assert.equal(negative.status,1);
 let cases=0,values=0,traps=0,invocations=0;
 for(const row of nestedCases()){
  try{
   writeFileSync(source,sourceFor(row,'factory'));
   const bytes=run(compiler,['emit-object',source],null);assert.ok(bytes.length>0);
   const repeated=run(compiler,['emit-object',source],null);assert.deepEqual(repeated,bytes);
   writeFileSync(obj,bytes);
   assert.equal(run('nm',['-u',obj]),'','guest object must have no external dependencies');
   run(cxx,[obs,dobj,obj,...wraps,'-o',exe]);
   const expected=(row.expected.outcome==='trap'?'trap':row.expected.value)+'\nDIRECT_ALLOC_CALLS=0\n';
   for(let i=0;i<2;i++){assert.equal(run(exe,['0']),expected);invocations++;}
   cases++;if(row.expected.outcome==='trap')traps++;else values++;
  }catch(e){throw Error('factory case '+row.id,{cause:e});}
 }
 assert.deepEqual({cases,values,traps,invocations},{cases:1452,values:811,traps:641,invocations:2904});
 console.log(JSON.stringify({cases,values,traps,invocations,directAllocCalls:0,positiveControl:true}));
}finally{rmSync(work,{recursive:true,force:true});}
