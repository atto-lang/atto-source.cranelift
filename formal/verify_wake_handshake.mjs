// Source-free bounded atomic-transition reference. No real scheduler or weak-memory proof.
function next(s,op,g,mut="none"){
 const {p,a,w,c,e}=s;
 if(op==="claim"&&p==="R"&&e<2)return {p:"X",a:false,w:false,c:false,e:e+1};
 if(op==="arm"&&p==="X"&&g===e&&!a&&!c)return {...s,a:true};
 if(op==="wake"&&g===e&&!c&&!w){
  if(p==="X"&&a)return mut==="dropEarly"?s:mut==="earlyReady"?{p:"R",a:false,w:false,c:false,e}:{...s,w:true};
  if(p==="P")return {p:"R",a:false,w:false,c:false,e};
 }
 if(op==="release"&&p==="X"&&g===e&&(a||c))return {p:c&&mut!=="ignoreCancel"?"T":w?"R":"P",a:false,w:false,c:false,e};
 if(op==="cancel"&&p!=="T"&&!c)return p==="X"?{...s,c:true}:{p:"T",a:false,w:false,c:false,e};
 return s;
}
function verify(){
 const initial={p:"R",a:false,w:false,c:false,e:0},queue=[initial],seen=new Set([JSON.stringify(initial)]);let transitions=0,checks=0;const mutants={dropEarly:0,earlyReady:0,ignoreCancel:0};
 const check=b=>{checks++;if(!b)throw Error("invariant")};
 for(let i=0;i<queue.length;i++){const s=queue[i];for(const op of ["claim","arm","wake","release","cancel"])for(let g=0;g<=2;g++){
 const t=next(s,op,g);transitions++;
 check(t.p==="X"||!(t.a||t.w||t.c));
 check(!t.w||t.a);
 check(t.e>=s.e&&t.e<=2);
 check(s.p!=="T"||t===s);
 check(!(op==="wake"&&s.p==="X")||t.p==="X");
 check(!(["arm","wake","release"].includes(op)&&g!==s.e)||t===s);
 check(!(op==="release"&&s.p==="X"&&g===s.e&&s.c)||t.p==="T");
 check(!(op==="release"&&s.p==="X"&&g===s.e&&s.w&&!s.c)||t.p==="R");
 check(!(op==="wake"&&s.p==="X"&&g===s.e&&s.a&&!s.c&&!s.w)||t.w);
 for(const m of Object.keys(mutants))if(JSON.stringify(next(s,op,g,m))!==JSON.stringify(t))mutants[m]++;
 const k=JSON.stringify(t);if(!seen.has(k)){seen.add(k);queue.push(t)}
 }}
 if(Object.values(mutants).some(n=>n===0))throw Error("mutant survived");
 return {scope:"SERIALIZED_WAKE_HANDSHAKE_REFERENCE",states:seen.size,transitions,checks,mutants}
}
console.log(JSON.stringify(verify()));
