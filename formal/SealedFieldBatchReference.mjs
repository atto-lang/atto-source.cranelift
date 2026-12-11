// Portable static metadata batch reference; not a compiler or runtime receipt.
import assert from 'node:assert/strict';
const blank = s => typeof s !== 'string' || /^[\u0009-\u000d\u001c-\u0020\u1680\u2000-\u2006\u2008-\u200a\u2028\u2029\u205f\u3000]*$/u.test(s);
const scalar = t => t === 'int' || t === 'bool';
const binding = b => b === 'let' || b === 'val';
const shape = r => r !== null && typeof r === 'object' && !blank(r.name) && scalar(r.type) && binding(r.binding);
const dense = x => {
    if (!Array.isArray(x)) return false;
    for (let i=0;i<x.length;i++) if (!Object.hasOwn(x,i)) return false;
    return true;
};
const ownerOK = x => dense(x) && x.length === 3 && x.every(v => !blank(v));
const listsOK = (rs,ss,ms) => dense(rs) && dense(ss) && dense(ms) && ms.every(m => !blank(m));
const sameOwner = (a,b) => ownerOK(a) && ownerOK(b) && a.every((v,i) => v === b[i]);
const legal = r => shape(r) && r.borrowed === false && r.generic === false && typeof r.mutableReferent === 'boolean' && !(r.binding === 'let' && r.mutableReferent);
const slotOK = s => shape(s) && typeof s.initialized === 'boolean';
const exact = (r,s) => s.initialized === true && s.type === r.type && s.binding === r.binding;
// Inputs are already authenticated immutable metadata. Validate the complete
// schema and every requirement, including collisions across contracts, before
// returning any proof. Null is denial; no partial result or runtime authority.
function verify(a,b,actor,sealed,requirements,slots,methods) {
    if (!sameOwner(a,b) || actor !== true || sealed !== true || !listsOK(requirements,slots,methods) || requirements.length === 0) return null;
    const storage = new Map();
    for (const s of slots) {
        if (!slotOK(s) || storage.has(s.name)) return null;
        storage.set(s.name,s);
    }
    const seen = new Set(), result = [];
    for (const r of requirements) {
        if (!legal(r) || seen.has(r.name) || methods.includes(r.name)) return null;
        const s = storage.get(r.name);
        if (!s || !exact(r,s)) return null;
        seen.add(r.name);
        result.push(r.name);
    }
    return Object.freeze(result);
}
function oracle(a,b,actor,sealed,requirements,slots,methods) {
    if (!sameOwner(a,b) || actor !== true || sealed !== true || !listsOK(requirements,slots,methods) || requirements.length === 0) return null;
    if (slots.some(s => !slotOK(s) || slots.filter(t => t.name === s.name).length !== 1)) return null;
    if (requirements.some(r => !legal(r) || requirements.filter(t => t.name === r.name).length !== 1 || methods.includes(r.name) ||
        slots.filter(s => s.name === r.name && exact(r,s)).length !== 1)) return null;
    return requirements.map(r => r.name);
}
const owner = ['pkg','billing','Worker'];
const req = (name,type,binding) => ({name,type,binding,borrowed:false,generic:false,mutableReferent:false});
const names = ['x','y'], types = ['int','bool'], bindings = ['let','val'];
const alphabet = names.flatMap(n => types.flatMap(t => bindings.map(b => req(n,t,b))));
const slots = alphabet.flatMap(({name,type,binding}) => [false,true].map(initialized => ({name,type,binding,initialized})));
function* sequences(items,depth,prefix=[]) {
    yield prefix;
    if (depth > 0) for (const item of items) yield* sequences(items,depth-1,[...prefix,item]);
}
let cases=0, accepted=0;
function check(a,b,actor,sealed,rs,ss,ms) {
    const actual=verify(a,b,actor,sealed,rs,ss,ms);
    assert.deepEqual(actual,oracle(a,b,actor,sealed,rs,ss,ms));
    if (actual !== null) { assert.ok(Object.isFrozen(actual)); accepted++; }
    cases++;
}
for (const rs of sequences(alphabet,3)) for (const ss of sequences(slots,2)) check(owner,owner,true,true,rs,ss,[]);
const x=req('x','int','let'), y=req('y','bool','val');
const good=[{name:'x',type:'int',binding:'let',initialized:true},{name:'y',type:'bool',binding:'val',initialized:true}];
for (const rs of [[x,y],[y,x],[x,x],[x,{...y,borrowed:true}],[x,{...y,generic:true}],[{...x,mutableReferent:true},y]])
    for (const ms of [[],['x'],['y']]) for (const actor of [true,false]) for (const sealed of [true,false])
        for (const b of [owner,['foreign','billing','Worker'],['pkg','foreign','Worker'],['pkg','billing','Other']]) check(owner,b,actor,sealed,rs,good,ms);
assert.deepEqual(verify(owner,owner,true,true,[x,y],good,[]),['x','y']);
assert.equal(verify(owner,owner,true,true,[x,y],[good[0]],[]),null);
assert.equal(verify(owner,owner,true,true,[x,y],[...good,good[1]],[]),null);
for (const bad of ['', ' ', '\t\r\n', '\u001c', '\u1680','\u2028','\u3000']) {
    assert.equal(verify([bad,'billing','Worker'],[bad,'billing','Worker'],true,true,[x],good,[]),null);
    assert.equal(verify(owner,owner,true,true,[x], [...good,{...good[1],name:bad}],[]),null);
}
const sparseOwner = ['pkg',,'Worker'];
assert.equal(verify(sparseOwner,sparseOwner,true,true,[x],good,[]),null);
assert.equal(verify(owner,owner,true,true,[x,,y],good,[]),null);
assert.equal(verify(owner,owner,true,true,[x],[good[0],,good[1]],[]),null);
assert.equal(verify(owner,owner,true,true,[x],good,Array(1)),null);
assert.equal(verify(owner,owner,true,true,[x],good,[' ']),null);
assert.equal(verify(owner,owner,true,true,null,good,[]),null);
for (let i=0;i<128;i++) assert.equal(blank(String.fromCodePoint(i)),(i>=9&&i<=13)||(i>=28&&i<=32));
for (const nonblank of ['\u00a0','\u0085','\u2007','\u202f']) assert.equal(blank(nonblank),false);
console.log(`SEALED_FIELD_BATCH_REFERENCE cases=${cases} accepted=${accepted} rejected=${cases-accepted}`);
