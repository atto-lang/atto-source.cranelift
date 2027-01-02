import assert from 'node:assert/strict';
import {writeFileSync,mkdtempSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {spawnSync} from 'node:child_process';
const compiler=process.argv[2];assert.ok(compiler);
const dir=mkdtempSync(join(tmpdir(),'cranelift-braced-return-'));
const run=(args)=>{const r=spawnSync(compiler,args,{encoding:'utf8',timeout:60000,maxBuffer:1024*1024});assert.ifError(r.error);assert.equal(r.signal,null);return r;};
const wrap=(body,args='1')=>'pub fnc choose(int a): int { '+body+' } pub fnc main(): int { return choose('+args+'); }\n';
const pos=[
 ['true',wrap('if a > 0 { return 42; } return 0;')],
 ['false',wrap('if a < 0 { return 0; } return 42;')],
 ['else',wrap('if a < 0 { return 0; } else { return 42; }')],
 ['nested',wrap('if a > 0 { if a eq 1 { return 42; } } return 0;')],
 ['outer-fi',wrap('if a > 0 then if a eq 1 { return 42; } fi return 0;')],
 ['outer-else',wrap('if a < 0 then if a eq 1 { return 1; } else return 42; fi return 0;')],
 ['lazy',wrap('if a > 0 { return Integer.div_trunc(1, a); } return 42;','0')],
 ['legacy',wrap('if a > 0 then return 42; fi return 0;')]
];
const neg=[
 ['nonbool',wrap('if a { return 42; } return 0;')],
 ['wrong-type',wrap('if false { return true; } return 42;')],
 ['missing-brace',wrap('if true { return 42; return 0;')],
 ['stray-fi',wrap('if true { return 42; } fi return 0;')],
 ['missing-fi',wrap('if true then return 42; return 0;')],
 ['missing-return',wrap('if a > 0 { return 42; }')],
 ['unsupported-set',wrap('if a > 0 { set a <- 42; } return a;')]
];
try{
 for(const [id,source] of pos){const input=join(dir,id+'.atto');writeFileSync(input,source);
  const check=run(['check',input]);assert.equal(check.status,0,check.stderr);
  const guest=run(['run',input]);assert.equal(guest.status,0,guest.stderr);assert.equal(guest.stdout,'42\n');assert.equal(guest.stderr,'');
  console.log(JSON.stringify({id,outcome:'GUEST_PASS'}));
 }
 for(const [id,source] of neg){const input=join(dir,id+'.atto');writeFileSync(input,source);
  for(const mode of ['check','run']){const r=run([mode,input]);assert.equal(r.status,1);assert.equal(r.stdout,'');assert.ok(r.stderr.trim());}
  console.log(JSON.stringify({id,outcome:'EXPECTED_REJECTION'}));
 }
 console.log(JSON.stringify({guests:pos.length,negative:neg.length}));
}finally{rmSync(dir,{recursive:true,force:true});}
