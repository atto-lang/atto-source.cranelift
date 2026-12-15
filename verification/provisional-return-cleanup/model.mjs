// Bounded abstract nested cleanup and provisional return ownership.
function verifyProvisionalReturn() {
  // Abstract two-scope model: outer token 0, inner token 1, provisional
  // result token 2. All events linearized; cleanup callbacks nonthrowing.
  // Policy under study: cancellation before publication wins over return
  // but not a previously latched fault. Provisional result drops last on
  // cancellation of an already-started normal exit. No runtime proof.
  const initial={n:0,phase:"body",serial:0,reason:null,escrow:false,active:-1,callbackTicket:0,done:[],transferred:false,published:null};
  const ops=["acquire","suspend","wake:1","wake:2","fault","cancel","return","start","park","complete:0:1","complete:0:2","complete:1:1","complete:1:2","complete:2:1","complete:2:2","resume","finish","publish"];
  const key=s=>JSON.stringify(s), eq=(a,b)=>key(a)===key(b);
  function step(s,op,mut) {
    const t={...s,done:[...s.done]};
    if(s.phase==="terminal")return s;
    if(op==="acquire"&&s.phase==="body"&&s.n<3)t.n++;
    else if(op==="suspend"&&s.phase==="body"&&s.serial<2){t.serial++;t.phase="bodyPending";}
    else if(op.startsWith("wake:")&&(s.phase==="bodyPending"||mut==="wakeAfterCancel"&&s.phase==="drain"&&s.serial>0)&&(Number(op.slice(5))===s.serial||mut==="ignoreWakeSerial"))t.phase="body";
    else if(op==="fault"&&s.phase==="body"){t.reason="fault";t.phase="drain";}
    else if(op==="return"&&s.phase==="body"&&s.n===3){t.reason="return";t.escrow=true;t.phase="drain";if(mut==="earlyTransfer")t.transferred=true;}
    else if(op==="cancel"){
      if(s.phase==="body"||s.phase==="bodyPending"){t.reason="cancel";t.phase="drain";}
      else if(s.reason==="return"||mut==="overwriteFault"&&s.reason==="fault")t.reason="cancel";
    }else if(op==="start"&&s.phase==="drain"){
      const available=Array.from({length:s.n},(_,i)=>i).filter(i=>!s.done.includes(i)&&!(s.escrow&&i===2));
      if(!available.length&&s.escrow&&s.reason==="cancel"&&!s.done.includes(2)&&mut!=="loseEscrow")available.push(2);
      if(available.length){t.active=mut==="fifo"?available[0]:available.at(-1);t.callbackTicket=0;t.phase="callback";}
    }else if(op==="park"&&s.phase==="callback"&&s.callbackTicket<2){t.callbackTicket++;t.phase="callbackPending";}
    else if(op.startsWith("complete:")&&s.phase==="callbackPending"){
      const [,id,ticket]=op.split(":");
      if((Number(id)===s.active||mut==="foreignCompletion")&&(Number(ticket)===s.callbackTicket||mut==="ignoreCompletionTicket"))t.phase=mut==="inlineCompletion"?"callback":"ready";
    }
    else if(op==="resume"&&s.phase==="ready")t.phase="callback";
    else if(op==="finish"&&s.phase==="callback"){
      t.done.push(s.active);if(mut==="doubleDrop")t.done.push(s.active);
      t.active=-1;t.callbackTicket=0;t.phase="drain";
    }else if(op==="publish"&&s.phase==="drain"){
      const target=s.reason==="return"?s.n-1:s.n;
      if(s.done.length===target||mut==="earlyPublish"||mut==="loseEscrow"&&s.escrow&&s.reason==="cancel"&&s.done.length===2){
        t.phase="terminal";t.published=s.reason;t.transferred=s.reason==="return"||mut==="transferCancelled"&&s.escrow;
      }
    }
    return t;
  }
  // Independent order oracle: exceptional prefix drops in reverse order;
  // after return, the escrow remains held through both other drops.
  function order(s){
    if(s.escrow)return s.reason==="cancel"?[1,0,2]:[1,0];
    return Array.from({length:s.n},(_,i)=>s.n-1-i);
  }
  function assert(ok,why){if(!ok)throw Error(why);}
  function invariant(s){
    const body=s.phase==="body"||s.phase==="bodyPending",terminal=s.phase==="terminal";
    assert(body===(s.reason===null),"body/exit phase");
    assert(!s.escrow||s.n===3,"escrow only after complete initialization");
    assert(eq(s.done,order(s).slice(0,s.done.length)),"ordered exactly-once cleanup");
    assert(s.done.length<=order(s).length,"cleanup inventory");
    assert((s.active>=0)===["callback","callbackPending","ready"].includes(s.phase),"callback ownership");
    if(s.active>=0)assert(s.active===order(s)[s.done.length],"next cleanup identity");
    assert(Number.isInteger(s.callbackTicket)&&s.callbackTicket>=0&&s.callbackTicket<=2,"bounded callback ticket");
    if(s.active<0)assert(s.callbackTicket===0,"no orphan callback ticket");
    if(["callbackPending","ready"].includes(s.phase))assert(s.callbackTicket>0,"pending ticket");
    assert(s.transferred===(terminal&&s.reason==="return"),"transfer only at successful publication");
    assert(s.published===(terminal?s.reason:null),"publication result");
    if(terminal)assert(s.done.length+Number(s.transferred)===s.n&&s.active===-1,"terminal conservation and quiescence");
  }
  function check(s,t,op){
    invariant(s);invariant(t);
    if(s.phase==="terminal")assert(eq(s,t),"terminal absorbs events");
    if(s.reason==="fault")assert(t.reason==="fault","first fault retained");
    if(s.reason!==null)assert(t.n===s.n,"no acquisition during exit");
    if(op.startsWith("wake:")) {
      const accept=s.phase==="bodyPending"&&Number(op.slice(5))===s.serial;
      assert(eq(t,accept?{...s,phase:"body"}:s),"exact body wake or stutter");
    }
    if(op.startsWith("complete:")){
      const [,id,ticket]=op.split(":");
      const accept=s.phase==="callbackPending"&&Number(id)===s.active&&Number(ticket)===s.callbackTicket;
      assert(eq(t,accept?{...s,phase:"ready"}:s),"exact completion enqueues only");
    }
    if(op==="cancel"&&s.active>=0)assert(t.active===s.active&&t.phase===s.phase&&t.callbackTicket===s.callbackTicket,"cancel cannot retire callback");
    if(op==="publish"&&s.phase==="drain"){
      const ready=s.done.length===order(s).length;
      assert((t.phase==="terminal")===ready,"publication iff inventory discharged");
    }
  }
  function explore(mut){
    const q=[{s:initial,trace:[]}],seen=new Set([key(initial)]),witnesses=new Set();let edges=0,repeatPark=0;
    for(let i=0;i<q.length;i++){
      const {s,trace}=q[i];invariant(s);
      if(s.phase==="callbackPending"&&s.callbackTicket===2)repeatPark++;
      if(s.phase==="terminal")witnesses.add(`${s.reason}:${s.n}:${Number(s.escrow)}`);
      for(const op of ops){
        const t=step(s,op,mut);edges++;
        try{check(s,t,op);}catch(e){return {bad:e.message,trace:[...trace,op]};}
        const k=key(t);if(!seen.has(k)){seen.add(k);q.push({s:t,trace:[...trace,op]});}
      }
    }
    return {states:q.length,edges,repeatPark,witnesses:[...witnesses].sort()};
  }
  const baseline=explore(null);assert(!baseline.bad,JSON.stringify(baseline));assert(baseline.repeatPark>0,"second callback suspension must be reachable");
  for(const w of ["return:3:1","cancel:3:1","fault:0:0","fault:1:0","fault:2:0","cancel:0:0","cancel:3:0"])assert(baseline.witnesses.includes(w),"missing reachability "+w);
  const mutants={};
  for(const m of ["earlyTransfer","loseEscrow","earlyPublish","ignoreWakeSerial","wakeAfterCancel","inlineCompletion","foreignCompletion","ignoreCompletionTicket","fifo","doubleDrop","overwriteFault","transferCancelled"]){
    const r=explore(m);assert(r.bad,"surviving mutant "+m);mutants[m]=r;
  }
  return {baseline,mutants};
}
console.log('PROVISIONAL_RETURN_MODEL_PASS '+JSON.stringify(verifyProvisionalReturn()));
