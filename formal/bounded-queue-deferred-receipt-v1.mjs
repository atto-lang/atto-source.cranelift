// Backend-neutral finite reference: queue commit is distinct from result publication.
// One pre-issued ticket per unique payload; bounded producers, no waiting readers, no reused tickets, no fairness of scheduling.
// Model only, not backend refinement or implementation qualification.
function explore(n,capacity,budget,mutation="none") {
 const init={closed:false,loc:Array(n).fill("fresh"),decision:Array(n).fill("none"),receipt:Array(n).fill(0),buffer:[],wait:[],accepted:[],delivered:[],returned:[]};
 const key=JSON.stringify, copy=s=>JSON.parse(key(s)), eq=(a,b)=>key(a)===key(b);
 const require=(v,m)=>{if(!v)throw Error(m)};
 const check=s=>{
  require(s.buffer.length<=capacity&&s.wait.length<=budget,"bounded capacity");
  require(!s.closed||s.wait.length===0,"closed waiters");
  require(eq(s.accepted,[...s.delivered,...s.buffer]),"committed FIFO");
  for(let i=0;i<n;i++){
   const l=s.loc[i],d=s.decision[i],p=s.receipt[i];
   require(["fresh","waiting","buffered","delivered","rejected","pre_cancelled"].includes(l),"payload location");
   for(const [location,list] of [["waiting",s.wait],["buffered",s.buffer],["delivered",s.delivered]])require(list.filter(j=>i===j).length===Number(l===location),"unique payload location");
   require(s.accepted.filter(j=>j===i).length===Number(l==="buffered"||l==="delivered"),"commit irrevocable");
   require(d===(l==="buffered"||l==="delivered"?"admit":l==="rejected"?"reject":"none"),"decision matches ownership");
   require(p===0||p===1,"exactly once publication");
   require(p===0||d!=="none","publication after decision");
   require(s.returned.filter(j=>j===i).length===Number(p===1&&d==="reject"),"recovery publication");
  }
 };
 const reject=(s,i)=>{s.loc[i]="rejected";s.decision[i]="reject"};
 const admit=(s,i)=>{s.loc[i]="buffered";s.decision[i]="admit";s.buffer.push(i);s.accepted.push(i)};
 function edges(s) {
  const out=[];const add=(label,f)=>{const t=copy(s);f(t);out.push([label,t])};
  for(let i=0;i<n;i++){
   const l=s.loc[i];
   if(l==="fresh")add("cancel before "+i,t=>{t.loc[i]="pre_cancelled"});
   if(l==="fresh"||l==="pre_cancelled")for(const async of [false,true])add((async?"async ":"try ")+i,t=>{
    if(t.closed||l==="pre_cancelled")reject(t,i);
    else if(t.buffer.length<capacity&&!t.wait.length)admit(t,i);
    else if(async&&t.wait.length<budget){t.loc[i]="waiting";t.wait.push(i)}
    else reject(t,i);
   });
   if(l==="waiting")add("cancel pending "+i,t=>{t.wait=t.wait.filter(j=>j!==i);reject(t,i)});
   if(l==="buffered"||l==="delivered")add("late cancel "+i,t=>{if(mutation==="late-cancel"&&!t.receipt[i]){t.buffer=t.buffer.filter(j=>j!==i);reject(t,i)}});
   if(s.decision[i]!=="none"&&!s.receipt[i]||mutation==="early-publish"&&l==="waiting"||mutation==="duplicate-publish"&&s.receipt[i]===1)add("publish "+i,t=>{t.receipt[i]++;if(t.decision[i]==="reject")t.returned.push(i)});
  }
  if(s.buffer.length)add("read",t=>{const i=t.buffer.shift();t.loc[i]="delivered";t.delivered.push(i);if(t.wait.length&&!t.closed)admit(t,mutation==="lifo"?t.wait.pop():t.wait.shift())});
  if(!s.closed)add("close",t=>{t.closed=true;for(const i of t.wait)reject(t,i);t.wait=[]});
  return out;
 }
 const seen=new Set([key(init)]),q=[[init,[]]];let transitions=0;
 for(let j=0;j<q.length;j++){
  const [s,path]=q[j];check(s);
  for(const [label,t] of edges(s)){
   transitions++;
   try{check(t);if(label==="read"&&s.wait.length&&!s.closed)require(t.accepted.at(-1)===s.wait[0],"FIFO pending promotion");if(s.closed)require(eq(s.accepted,t.accepted),"no admission after close");if(label==="close")require(eq(s.buffer,t.buffer),"close keeps committed buffer");}
   catch(e){return {trace:[...path,label],failure:e.message}}
   const k=key(t);if(!seen.has(k)){seen.add(k);q.push([t,[...path,label]])}
  }
 }
 return {states:seen.size,transitions};
}
const baseline = [[[2,1,1],{"states":134,"transitions":515}],[[3,1,1],{"states":1212,"transitions":6462}],[[3,1,2],{"states":1224,"transitions":6528}],[[3,2,1],{"states":1452,"transitions":7902}]];
const mutations = [["late-cancel",{"trace":["try 0","late cancel 0"],"failure":"committed FIFO"}],["early-publish",{"trace":["try 0","async 1","publish 1"],"failure":"publication after decision"}],["duplicate-publish",{"trace":["try 0","publish 0","publish 0"],"failure":"exactly once publication"}],["lifo",{"trace":["try 0","async 1","async 2","read"],"failure":"FIFO pending promotion"}]];
for (const [c, expected] of baseline) {const result=explore(...c);if(JSON.stringify(result)!==JSON.stringify(expected))throw Error(JSON.stringify({c,result,expected}));console.log('baseline',JSON.stringify({c,...result}));}
for (const [m,expected] of mutations) {const result=explore(3,1,2,m);if(JSON.stringify(result)!==JSON.stringify(expected))throw Error(JSON.stringify({m,result,expected}));console.log(m,JSON.stringify(result));}
