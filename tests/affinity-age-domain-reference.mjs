// Independent bounded reference; not actual scheduler code or a liveness proof.
// Queue is ordered oldest first; valid denotes a live generation-safe affinity token.
// Age is abstract dispatch age, not wall-clock time. No stealing across domains.
function select(q,worker,domain,grace,mutant="none"){
 const eligible=q.filter(j=>j.ready && (mutant==="crossDomain"||j.domain===domain));
 if(!eligible.length)return null;
 const old=eligible.find(j=>j.age>=grace);
 if(old&&mutant!=="strictAffinity")return old;
 return eligible.find(j=>j.home===worker&&(j.valid||mutant==="staleGeneration"))??eligible[0];
}
function verify(){
 let checks=0,states=0;const mutants={strictAffinity:0,crossDomain:0,staleGeneration:0};
 const variants=[];for(const ready of [false,true])for(const domain of [0,1])for(const home of [0,1])for(const valid of [false,true])variants.push({ready,domain,home,valid});
 for(const a of variants)for(const b of variants)for(const c of variants)for(let aa=0;aa<=3;aa++)for(let ba=0;ba<=aa;ba++)for(let ca=0;ca<=ba;ca++)for(const worker of [0,1])for(const domain of [0,1])for(const grace of [0,1,2,3]){
 const q=[{...a,id:0,age:aa},{...b,id:1,age:ba},{...c,id:2,age:ca}];
 const e=q.filter(j=>j.ready&&j.domain===domain);
 const expected=e.length===0?null:e[0].age>=grace?e[0]:e.filter(j=>j.valid&&j.home===worker)[0]??e[0];
 const picked=select(q,worker,domain,grace);states++;
 function check(ok){checks++;if(!ok)throw Error("invariant failure");}
 check(picked===expected);
 check(picked===null||picked.ready);
 check(picked===null||picked.domain===domain);
 check((picked===null)===(e.length===0));
 check(!e.length||e[0].age<grace||picked===e[0]);
 for(const m of Object.keys(mutants))if(select(q,worker,domain,grace,m)!==expected)mutants[m]++;
 }
 if(Object.values(mutants).some(n=>n===0))throw Error("undetected mutation");
 return {scope:"HOST_REFERENCE_ONLY",states,checks,mutants};
}
console.log(JSON.stringify(verify()));
