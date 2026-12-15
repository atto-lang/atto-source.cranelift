// Independent deterministic sequential oracle for native queue differential replay.
// Columns: op actor generation from to expected. No runtime or concurrency proof.
let seed=0x1badf00d;
function random(n){seed^=seed<<13;seed^=seed>>>17;seed^=seed<<5;return (seed>>>0)%n;}
const actors=Array.from({length:8},()=>({g:0,p:0,l:0,m:0}));
const lanes=Array.from({length:4},()=>[]);
const counts=Array(6).fill(0);
function step(op,id,g,from,to){
 const a=actors[id],q=lanes[from],dst=lanes[to];
 if(op===0){if(!a||!q||a.p||q.length===2)return 0;a.g++;a.p=1;a.l=from;a.m=0;q.push(id);return a.g;}
 if(op===5){if(!q||!q.length)return 0;const i=q.at(-1);return actors[i].g*16+i+1;}
 if(!a||!g||a.g!==g)return 0;
 if(op===4){if(a.p!==2||a.l!==from)return 0;a.p=0;return 1;}
 if(a.p!==1)return 0;
 if(op===3){lanes[a.l].splice(lanes[a.l].indexOf(id),1);a.p=0;return 1;}
 if(!q||a.l!==from)return 0;
 if(op===2){if(q[0]!==id)return 0;q.shift();a.p=2;return 1;}
 if(!dst||from===to||Math.floor(from/2)!==Math.floor(to/2)||q.at(-1)!==id||dst.length===2||a.m===2)return 0;
 q.pop();dst.push(id);a.l=to;a.m++;return 1;
}
for(let i=0;i<50000;i++){
 const op=random(6),id=random(9),from=random(5),to=random(5);
 const current=actors[id]?.g??0;const mode=random(4);
 const g=mode===0?Math.max(0,current-1):mode===1?current+1:current;
 const result=step(op,id,g,from,to);if(result)counts[op]++;
 if(lanes.some(q=>q.length>2)||new Set(lanes.flat()).size!==lanes.flat().length||actors.some((a,j)=>a.p===1?!lanes[a.l].includes(j):lanes.flat().includes(j)))throw Error('oracle invariant');
 console.log(op,id,g,from,to,result);
}
if(counts.some(x=>!x))throw Error('unexercised operation');
console.error('TRACE_ORACLE_PASS rows=50000 positive='+counts.join(','));
