// Bounded abstract reference; no compiler refinement or general cleanup proof.
const result = (function verifyNestedSlot(){
  // Abstract two-level lowering, literal nonthrowing cleanup, no runtime refinement.
  const values=[-1,0,1], events=["register","write","cleanup","publish","throw","unwind"];
  const key=x=>JSON.stringify(x);
  function fresh(){return {depth:0,frames:[{writes:0,value:0,pending:0,ready:false},{writes:0,value:0,pending:0,ready:false}],trace:[],done:false,error:false,result:null}}
  function lower(p,m=""){
    let s=fresh();
    const log=(...x)=>s.trace.push(x);
    function run(n,depth){
      const f=s.frames[depth];s.depth=depth;
      log("select",depth,n.subject);
      for(let i=0;i<n.cleanups;i++){f.pending++;log("register",depth,i)}
      let v=n.value;
      if(n.child){
        const r=run(n.child,depth+1);s.depth=depth;
        if(r.error&&m!=="swallow_throw"){unwind(f,depth);return {error:true}}
        v=(r.value??0)+n.value;
      }
      if(n.fail){log("throw",depth);unwind(f,depth);return {error:true}}
      if(m==="read_sentinel"){log("publish",depth,f.value);f.ready=true}
      if(m!=="skip_write"){f.value=v;f.writes++;log("write",depth,v)}
      if(m==="double_write"){f.writes++;log("write",depth,v)}
      if(m==="early_publish"){log("publish",depth,f.value);f.ready=true}
      unwind(f,depth);
      if(!f.ready){f.ready=true;log("publish",depth,f.value)}
      return {value:f.value};
    }
    function unwind(f,d){
      const count=f.pending;
      for(let i=0;i<count;i++){log("cleanup",d,m==="fifo"?i:count-1-i);f.pending--}
    }
    const r=run(p,0);
    s.done=true;s.error=!!r.error;s.result=r.error?null:r.value;
    return {trace:s.trace,result:s.result,error:s.error,frames:s.frames.map(f=>[f.writes,f.pending,f.ready])};
  }
  function oracle(p){
    function evalNode(n,d){
      const prefix=[["select",d,n.subject],...Array.from({length:n.cleanups},(_,i)=>["register",d,i])];
      const tail=Array.from({length:n.cleanups},(_,i)=>["cleanup",d,n.cleanups-i-1]);
      const child=n.child?evalNode(n.child,d+1):null;
      const before=prefix.concat(child?.trace??[]);
      const childFrames=child?.frames??[[0,0,false]];
      if(child?.error||n.fail){return {trace:before.concat(child?.error?[]:[["throw",d]],tail),error:true,result:null,frames:[[0,0,false],...(d===0?childFrames:[])]}}
      const value=n.value+(child?.result??0);
      return {trace:before.concat([["write",d,value]],tail,[["publish",d,value]]),error:false,result:value,frames:[[1,0,true],...(d===0?childFrames:[])]}
    }
    return evalNode(p,0);
  }
  const nodes=[];for(const subject of [false,true])for(const value of values)for(const cleanups of [0,1,2])for(const fail of [false,true])nodes.push({subject,value,cleanups,fail});
  let cases=0,normal=0,abrupt=0;const mutations={read_sentinel:0,skip_write:0,double_write:0,early_publish:0,swallow_throw:0,fifo:0};
  for(const outer of nodes)for(const child of [null,...nodes]){
    const p={...outer,child};const expected=oracle(p),actual=lower(p);cases++;
    if(key(actual.trace)!==key(expected.trace)||actual.result!==expected.result||actual.error!==expected.error||key(actual.frames)!==key(expected.frames))throw Error("refinement mismatch "+key(p));
    if(actual.error)abrupt++;else normal++;
    for(const m of Object.keys(mutations)){const x=lower(p,m);if(key(x)!==key(actual))mutations[m]++}
  }
  if(Object.values(mutations).some(x=>!x))throw Error("surviving mutant");
  return {scope:"ABSTRACT_NESTED_SLOT_ONLY",cases,normal,abrupt,mutations};
})();
if (JSON.stringify(result) !== "{\"scope\":\"ABSTRACT_NESTED_SLOT_ONLY\",\"cases\":1332,\"normal\":342,\"abrupt\":990,\"mutations\":{\"read_sentinel\":666,\"skip_write\":666,\"double_write\":666,\"early_publish\":516,\"swallow_throw\":648,\"fifo\":732}}") throw Error('census mismatch');
console.log(JSON.stringify(result));
