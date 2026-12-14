import fs from 'node:fs';
import assert from 'node:assert/strict';
const {instance} = await WebAssembly.instantiate(fs.readFileSync(process.argv[2]));
const e=instance.exports;
const a=new Int16Array(e.memory.buffer,e.a_ptr(),65536),b=new Int16Array(e.memory.buffer,e.b_ptr(),65536);
let checks=0;
function eq(x,y,msg){checks++;assert.equal(x,y,msg);}
function run(n,label){let sum=0n;for(let i=0;i<n;i++)sum+=BigInt(a[i])*BigInt(b[i]);let q=sum/32768n;let f=Number(q>32767n?32767n:q< -32768n?-32768n:q);eq(e.dot(n),sum,`dot ${label} n=${n}`);eq(e.finish(n),f,`finish ${label} n=${n}`);}
for(const n of [-2147483648,-1,0,65537,2147483647]) {eq(e.dot(n),-9223372036854775808n,'invalid count');eq(e.finish(n),-2147483648,'invalid finish');}
a.fill(-32768);b.fill(-32768);run(8,'positive overflow pair');run(1,'tail');
const ends=[-32768,-32767,-1,0,1,32766,32767];
for(const x of ends)for(const y of ends)for(const z of ends)for(const w of ends){for(let i=0;i<8;i++){a[i]=i%2?z:x;b[i]=i%2?w:y;}run(8,'endpoints');}
let seed=0x91db0251;function next(){seed^=seed<<13;seed^=seed>>>17;seed^=seed<<5;return (seed&65535)-32768;}
for(let t=0;t<65536;t++){const n=1+t%39;for(let i=0;i<n;i++){a[i]=next();b[i]=next();}if(t%16===0&&n>=8){a[0]=a[4]=b[0]=b[4]=-32768;}run(n,'mixed');}
for(const mode of [0,1,2]){a.fill(-32768);for(let i=0;i<65536;i++)b[i]=mode===0?-32768:mode===1?32767:i%2?-32768:32767;for(const n of [65528,65529,65530,65531,65532,65533,65534,65535,65536])run(n,`full ${mode}`);}
console.log(`WASM_SIMD_REFERENCE_PASS checks=${checks}`);
