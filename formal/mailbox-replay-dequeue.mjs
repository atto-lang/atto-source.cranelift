// Host-only bounded mailbox replay reference. Not Rust or guest execution.
function model(){
 const ops=["reserveA","reserveB","commitFirst","commitLast","rollbackFirst","close","abort","poll"];
 const initial={next:0,closed:false,pending:[],queue:[]};
 const key=s=>JSON.stringify(s);
 function step(s,op){let n=JSON.parse(key(s));if(op==="reserveA"||op==="reserveB"){if(n.closed||n.next===3||n.pending.length+n.queue.length===2)return null;n.pending.push({id:++n.next,value:op==="reserveA"?7:8})}else if(op.startsWith("commit")){if(n.closed||!n.pending.length)return null;n.queue.push(n.pending.splice(op==="commitFirst"?0:n.pending.length-1,1)[0])}else if(op==="rollbackFirst"){if(!n.pending.length)return null;n.pending.shift()}else if(op==="close"){n.closed=true;n.pending=[]}else if(op==="abort"){n.closed=true;n.pending=[];n.queue=[]}else if(op==="poll"){if(n.queue.length)n.queue.shift()}return n}
 function observe(s){return s.queue.length?{kind:"message",...s.queue[0]}:{kind:s.closed?"closed":"empty"}}
 function replay(s,expected,m=""){const a=observe(s);let ok=key(a)===key(expected);if(m==="ignore-id"&&a.kind==="message"&&expected.kind==="message")ok=a.value===expected.value;if(m==="ignore-value"&&a.kind==="message"&&expected.kind==="message")ok=a.id===expected.id;if(m==="collapse-empty"&&a.kind!=="message"&&expected.kind!=="message")ok=true;if(!ok)return m==="dequeue-on-mismatch"?step(s,"poll"):null;return step(s,"poll")}
 const candidates=[{kind:"closed"},{kind:"empty"}];for(let id=1;id<=4;id++)for(let value of [7,8])candidates.push({kind:"message",id,value});
 const states=[initial],seen=new Set([key(initial)]),mutations={"ignore-id":0,"ignore-value":0,"collapse-empty":0,"dequeue-on-mismatch":0};let edges=0,checks=0,matched=0,denied=0;
 for(let i=0;i<states.length;i++){const s=states[i];for(const op of ops){edges++;const n=step(s,op);if(n&&!seen.has(key(n))){seen.add(key(n));states.push(n)}}for(const e of candidates){checks++;const expected=key(e)===key(observe(s)),n=replay(s,e);if(expected){matched++;if(!n||key(n)!==key(step(s,"poll")))throw Error("matching dequeue")}else{denied++;if(n!==null)throw Error("mismatch accepted")}for(const m of Object.keys(mutations)){if(!expected&&replay(s,e,m)!==null)mutations[m]++}}}
 if(Object.values(mutations).some(v=>!v))throw Error("missing mutant");
 return {scope:"finite serialized mailbox reference; two slots, three serials, two values",states:states.length,edges,checks,matched,denied,mutations}
}
console.log(JSON.stringify(model(),null,2));
