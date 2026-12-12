// Bounded task/worker-labelled STOP refinement. See verify() for scope.
function verify() {
  // A finite labelled refinement of the shared STOP-only aggregate model.
  // A task index is an immutable accepted identity; a worker slot is immutable.
  // No new admission, generation reuse, weak memory, or concrete runtime claim.
  const Q=0,R=1,D=2,O=3,F=4,T=5,X=-3,I=-2,P=-1;
  const require=(ok,msg)=>{if(!ok)throw Error(msg)};
  const copy=s=>({tasks:s.tasks.slice(),workers:s.workers.slice(),returned:s.returned});
  const projection=s=>{
    const counts=Array(6).fill(0);
    for(const t of s.tasks)counts[t]++;
    return [...counts,s.workers.filter(w=>w!==X).length,s.workers.filter(w=>w===P).length,+s.returned];
  };
  const valid=(s,cap)=>{
    if(s.tasks.some(t=>!Number.isInteger(t)||t<Q||t>T))return false;
    if(s.workers.some(w=>!Number.isInteger(w)||w<X||w>=s.tasks.length))return false;
    if(s.tasks.some((t,i)=>s.workers.filter(w=>w===i).length!==(t===R?1:0)))return false;
    const a=projection(s);
    return a[Q]<=cap&&(!s.returned||(!a[Q]&&!a[D]));
  };
  const rank=a=>2*a[Q]+a[R]+a[D]+a[O]+a[6]+a[7]+1-a[8];
  const physical=a=>a[Q]+a[R]+a[D]+a[O]+a[6]+a[7]===0;
  const ready=s=>s.returned&&physical(projection(s));
  // Separate aggregate implementation of the nine canonical guarded transitions.
  const abstract=a=>{
    const [q,r,d,o,, ,w,p,u]=a;
    const out=new Map();
    const put=(kind,guard,delta)=>{
      if(!guard)return;
      const b=a.slice();
      for(const [i,v] of delta)b[i]+=v;
      out.set(kind,b.join(','));
    };
    put('claim',q>0&&p>0,[[Q,-1],[R,1],[7,-1]]);
    put('remove-own',q>0&&!u,[[Q,-1],[D,1]]);
    put('remove-other',q>0,[[Q,-1],[O,1]]);
    put('settle-own',d>0,[[D,-1],[T,1]]);
    put('settle-other',o>0,[[O,-1],[T,1]]);
    put('finish',r>0,[[R,-1],[F,1]]);
    put('abandon',p>0,[[7,-1]]);
    put('exit',w>r+p,[[6,-1]]);
    put('return',!u&&!q&&!d,[[8,1]]);
    return out;
  };
  function step(s,a,mut=''){
    const n=copy(s),{kind,t,w}=a;
    switch(kind){
      case 'claim':
        if(s.tasks[t]!==Q||s.workers[w]!==P)return null;
        n.tasks[t]=R;n.workers[w]=t;
        if(mut==='wrong-carrier'){
          const v=s.workers.findIndex(x=>x>=0);
          if(v!==-1){n.workers[w]=s.workers[v];n.workers[v]=t}
        }
        break;
      case 'remove-own':
        if(s.tasks[t]!==Q||s.returned)return null;n.tasks[t]=D;break;
      case 'remove-other':
        if(s.tasks[t]!==Q)return null;n.tasks[t]=O;break;
      case 'settle-own':
      case 'settle-other':
        if(s.tasks[t]!== (kind==='settle-own'?D:O))return null;n.tasks[t]=T;
        if(mut==='double-settle'){
          const j=s.tasks.findIndex((x,i)=>i!==t&&(x===D||x===O));
          if(j!==-1)n.tasks[j]=T;
        }
        break;
      case 'finish':
        if(s.workers[w]!==t||s.tasks[t]!==R)return null;
        n.tasks[t]=F;n.workers[w]=I;
        if(mut==='wrong-task'){
          const j=s.tasks.findIndex((x,i)=>i!==t&&x!==R&&x!==F);
          if(j!==-1){n.tasks[t]=n.tasks[j];n.tasks[j]=F}
        }
        break;
      case 'abandon':
        if(s.workers[w]!==P)return null;n.workers[w]=I;break;
      case 'exit':
        if(s.workers[w]!==I&&!(mut==='exit-precheck'&&s.workers[w]===P))return null;
        n.workers[w]=X;break;
      case 'return':
        if(s.returned||s.tasks.includes(Q)||(s.tasks.includes(D)&&mut!=='early-return'))return null;
        n.returned=true;break;
      default:throw Error(kind);
    }
    return n;
  }
  function frame(s,a,n){
    // Check that all identities not named by this operation are unchanged.
    const taskActions=['claim','remove-own','remove-other','settle-own','settle-other','finish'];
    const workerActions=['claim','finish','abandon','exit'];
    return n.tasks.length===s.tasks.length&&n.workers.length===s.workers.length&&
      s.tasks.every((v,i)=>(taskActions.includes(a.kind)&&i===a.t)||n.tasks[i]===v)&&
      s.workers.every((v,i)=>(workerActions.includes(a.kind)&&i===a.w)||n.workers[i]===v)&&
      (a.kind==='return'||s.returned===n.returned);
  }
  const counts={states:0,attempts:0,edges:0,abstractEdges:0,returnedLive:0,physicalPendingReturn:0,ready:0};
  const mutations={'wrong-carrier':0,'wrong-task':0,'double-settle':0,'exit-precheck':0,'early-return':0,'logical-only-reclaim':0};
  const kinds=Object.fromEntries(['claim','remove-own','remove-other','settle-own','settle-other','finish','abandon','exit','return'].map(k=>[k,0]));
  for(let N=0;N<=3;N++)for(let C=1;C<=3;C++)for(let cap=1;cap<=3;cap++){
    const ops=[{kind:'return'}];
    for(let t=0;t<N;t++){
      for(const kind of ['remove-own','remove-other','settle-own','settle-other'])ops.push({kind,t});
      for(let w=0;w<C;w++)for(const kind of ['claim','finish'])ops.push({kind,t,w});
    }
    for(let w=0;w<C;w++)for(const kind of ['abandon','exit'])ops.push({kind,w});
    const workers=Array(C).fill(X),tasks=Array(N).fill(Q);
    function examine(returned){
      const s={tasks:tasks.slice(),workers:workers.slice(),returned};
      if(!valid(s,cap))return;
      counts.states++;
      const a=projection(s),expected=abstract(a),seen=new Set();
      counts.abstractEdges+=expected.size;
      if(returned&&!physical(a)){counts.returnedLive++;mutations['logical-only-reclaim']++}
      if(!returned&&physical(a))counts.physicalPendingReturn++;
      if(ready(s))counts.ready++;
      function good(op,n){
        if(!valid(n,cap)||!frame(s,op,n))return false;
        const b=projection(n);
        return expected.get(op.kind)===b.join(',')&&rank(b)===rank(a)-(op.kind==='claim'?2:1)&&
          (!ready(s)||ready(n))&&(!physical(a)||physical(b));
      }
      for(const op of ops){
        counts.attempts++;
        const n=step(s,op);
        if(n){
          require(good(op,n),'forward refinement '+JSON.stringify({s,op,n}));
          seen.add(op.kind);counts.edges++;kinds[op.kind]++;
        }
        for(const m of ['wrong-carrier','wrong-task','double-settle','exit-precheck','early-return']){
          const bad=step(s,op,m);
          if(bad&&!good(op,bad))mutations[m]++;
        }
      }
      require(seen.size===expected.size&&[...expected.keys()].every(k=>seen.has(k)),'backward coverage');
      if(ready(s))require(!seen.size,'reclaim-ready state not absorbing');
    }
    function enumerateWorkers(i){
      if(i===C){examine(false);examine(true);return}
      for(let w=X;w<N;w++){workers[i]=w;enumerateWorkers(i+1)}
    }
    function enumerateTasks(i){
      if(i===N){enumerateWorkers(0);return}
      for(let t=Q;t<=T;t++){tasks[i]=t;enumerateTasks(i+1)}
    }
    enumerateTasks(0);
  }
  require(Object.values(kinds).every(x=>x>0),'missing transition coverage');
  require(Object.values(mutations).every(x=>x>0),'undetected mutation');
  require(counts.returnedLive>0&&counts.physicalPendingReturn>0&&counts.ready>0,'missing terminal distinctions');
  return {bounds:{tasks:3,carriers:3,capacity:3},counts,kinds,mutations};
}
const actual=verify();
const expected={"bounds":{"tasks":3,"carriers":3,"capacity":3},"counts":{"states":36081,"attempts":1161405,"edges":144934,"abstractEdges":119667,"returnedLive":8631,"physicalPendingReturn":135,"ready":135},"kinds":{"claim":9538,"remove-own":12054,"remove-other":12054,"settle-own":13389,"settle-other":19587,"finish":15366,"abandon":27090,"exit":27090,"return":8766},"mutations":{"wrong-carrier":1854,"wrong-task":13074,"double-settle":17217,"exit-precheck":27090,"early-return":7791,"logical-only-reclaim":8631}};
if(JSON.stringify(actual)!==JSON.stringify(expected))throw Error('coverage drift');
console.log('STOP_IDENTITY_REFINEMENT_PASS '+JSON.stringify(actual));
