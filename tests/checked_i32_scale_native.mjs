// Compiler-backed native object comparison; --manifest-only checks source/oracle data only.
import assert from 'node:assert/strict';
import {writeFileSync,mkdtempSync,rmSync} from 'node:fs';
import {spawnSync} from 'node:child_process';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
const MIN=-2147483648n, MAX=2147483647n;
const source=(lo,hi,expr)=>`pub fnc main(i32 x): i32 { do if x >= ${lo} && x <= ${hi} then return ${expr}; else return 0; fi }`;
const cases=[],denials=[];
for(let k=1n;k<=30n;k++){
    const m=1n<<k,lo=MIN/m,hi=MAX/m;
    for(const expr of [`x * ${m}`,`${m} * x`]){
        const vectors=[...new Set([MIN,MAX,lo-1n,lo,lo+1n,hi-1n,hi,hi+1n,-1n,0n,1n])];
        cases.push({source:source(lo,hi,expr),vectors:vectors.map(x=>[x,x>=lo&&x<=hi?x*m:0n])});
        denials.push(source(lo-1n,hi,expr),source(lo,hi+1n,expr));
    }
}
const retained=[['x * 0',x=>0n],['x * 1',x=>x],['x * 3',x=>x*3n],['x * -3',x=>x*(-3n)],['(x + 1) * 2',x=>(x+1n)*2n]];
const extras=retained.map(([expr,f])=>({source:source(-10n,10n,expr),vectors:Array.from({length:23},(_,i)=>{const x=BigInt(i-11);return [x,x>=-10n&&x<=10n?f(x):0n];})}));
extras.push({source:source(-10n,10n,'(x * 8) + 3'),vectors:[-11n,-10n,-1n,0n,1n,10n,11n].map(x=>[x,x>=-10n&&x<=10n?x*8n+3n:0n])});
extras.push({source:'pub fnc main(i32 x): i32 { do if x < -2147483648 then return x * 2; else return 0; fi }',vectors:[[MIN,0n],[0n,0n],[MAX,0n]]});
denials.push(source(1073741824n,1073741824n,'(x * 2) - 1'),source(-1073741824n,1073741823n,'(x * 2) + 2'));
const negativeCases=[],negativeDenials=[];
for(let k=0n;k<=31n;k++){
    const m=1n<<k,f=-m,lo=-(MAX/m),hi=(-MIN/m)>MAX?MAX:(-MIN/m);
    for(const expr of ['x * '+f,f+' * x']){
        const vectors=[...new Set([MIN,MAX,lo-1n,lo,lo+1n,hi-1n,hi,hi+1n,-1n,0n,1n])].filter(x=>x>=MIN&&x<=MAX);
        negativeCases.push({source:source(lo,hi,expr),vectors:vectors.map(x=>[x,x>=lo&&x<=hi?x*f:0n])});
        if(lo>MIN)negativeDenials.push(source(lo-1n,hi,expr));
        if(hi<MAX)negativeDenials.push(source(lo,hi+1n,expr));
    }
}
const negativeValues=negativeCases.reduce((a,c)=>a+c.vectors.length,0);
assert.deepEqual([negativeCases.length,negativeValues,negativeDenials.length],[64,682,126]);
const valueCount=cases.reduce((a,c)=>a+c.vectors.length,0), extraCount=extras.reduce((a,c)=>a+c.vectors.length,0);
assert.deepEqual([cases.length,valueCount,extras.length,extraCount,denials.length],[60,654,7,125,122]);
for(const c of [...cases,...extras,...negativeCases])for(const [x,y] of c.vectors){assert.ok(x>=MIN&&x<=MAX);assert.ok(y>=MIN&&y<=MAX);}
if(process.argv[2]==='--manifest-only'){
    console.log(`CLIF_SCALE_MANIFEST_ONLY cases=${cases.length+extras.length} values=${valueCount+extraCount} denials=${denials.length}`);
    console.log('CLIF_NEGATIVE_SCALE_MANIFEST_ONLY cases='+negativeCases.length+' values='+negativeValues+' denials='+negativeDenials.length);
}else{
    const compiler=resolve(process.argv[2]??'target/debug/orescranelift');
    const dir=mkdtempSync(join(tmpdir(),'clif-scale-'));
    const src=join(dir,'guest.atto'),host=join(dir,'host.c');
    function run(bin,args){const r=spawnSync(bin,args,{timeout:30000,maxBuffer:4*1024*1024});assert.ifError(r.error);return r;}
    function ok(r){assert.equal(r.signal,null);assert.equal(r.status,0,r.stderr.toString());return r.stdout;}
    function emit(s,mode){writeFileSync(src,s);return run(compiler,[mode,src]);}
    function build(s,mode,label){
        const bytes=ok(emit(s,mode));assert.ok(bytes.length>0);
        const obj=join(dir,label+'.o'),exe=join(dir,label);writeFileSync(obj,bytes);
        ok(run('cc',['-std=c11','-O2','-Wall','-Wextra','-Werror',host,obj,'-o',exe]));return exe;
    }
    try{
        writeFileSync(host,`#include <stdint.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <errno.h>
extern int32_t atto_guest_main(int32_t);
int main(int argc,char**argv){if(argc!=2)return 65;char *end;errno=0;intmax_t x=strtoimax(argv[1],&end,10);if(errno||end==argv[1]||*end||x<INT32_MIN||x>INT32_MAX)return 65;printf("%" PRId32 "\\n",atto_guest_main((int32_t)x));return 0;}
`);
        let objects=0,values=0,staticDenials=0;
        for(const c of [...cases,...extras]){
            const a=build(c.source,'emit-object-static-i32','baseline');
            const b=build(c.source,'emit-object-static-i32-scale','optimized');objects+=2;
            for(const [x,y] of c.vectors){for(const exe of [a,b]){const r=run(exe,[String(x)]);assert.equal(ok(r).toString(),String(y)+'\n');assert.equal(r.stderr.length,0);}values++;}
        }
        for(const s of denials){const r=emit(s,'emit-object-static-i32-scale');assert.equal(r.signal,null);assert.equal(r.status,1);assert.equal(r.stdout.length,0);assert.match(r.stderr.toString(),/E_CHECKED_I32_UNPROVEN/);staticDenials++;}
        assert.deepEqual([objects,values,staticDenials],[134,779,122]);
        console.log(`CLIF_SCALE_NATIVE_PASS objects=${objects} values=${values} static_denials=${staticDenials}`);
        let negativeObjects=0,negativeChecks=0,negativeRejected=0;
        for(const c of negativeCases){
            const a=build(c.source,'emit-object-static-i32','negative-baseline');
            const b=build(c.source,'emit-object-static-i32-scale','negative-optimized');negativeObjects+=2;
            for(const [x,y] of c.vectors){for(const exe of [a,b]){const r=run(exe,[String(x)]);assert.equal(ok(r).toString(),String(y)+'\n');assert.equal(r.stderr.length,0);}negativeChecks++;}
        }
        for(const s of negativeDenials){
            for(const mode of ['emit-object-static-i32','emit-object-static-i32-scale']){
                const r=emit(s,mode);assert.equal(r.signal,null);assert.equal(r.status,1);assert.equal(r.stdout.length,0);assert.match(r.stderr.toString(),/E_CHECKED_I32_UNPROVEN/);
            }
            negativeRejected++;
        }
        assert.deepEqual([negativeObjects,negativeChecks,negativeRejected],[128,682,126]);
        console.log('CLIF_NEGATIVE_SCALE_NATIVE_PASS objects='+negativeObjects+' values='+negativeChecks+' static_denials='+negativeRejected);
    }finally{rmSync(dir,{recursive:true,force:true});}
}
