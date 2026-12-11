// Bounded abstract concurrent STOP drain model, not a backend refinement.
// Two STOP callers, two task identities, two queue locations, one prechecking worker.
// Queue removal and physical retirement receipt are distinct atomic operations.
// A caller's result is local; it is not a global physical-quiescence certificate.
function verify(mut = '') {
  const initial={stop:false,c:[0,0],pre:false,permit:2,t:[['new',0,0],['new',0,0]]};
  // caller cursor: 0 not started, 1 queue0, 2 queue1, 3 receipt fence, 4 returned.
  // task: [phase,accepted,terminal receipts].
  const actions=[['check'],['miss'],...[0,1].flatMap(i=>[['start',i],['advance',i],['done',i]]),
    ...[0,1].flatMap(i=>[['submit',i,0],['submit',i,1],['claim',i],['run',i],
      ...[0,1].flatMap(j=>[['remove',j,i],['receipt',j,i]])])];
  const queued=p=>p==='q0'||p==='q1';
  const held=(p,j)=>p==='h'+j;
  const returned=(p,j)=>p==='r'+j;
  const clone=s=>({stop:s.stop,c:s.c.slice(),pre:s.pre,permit:s.permit,t:s.t.map(t=>t.slice())});
  const key=JSON.stringify;
  function step(s,a){
    const [op,i,j]=a,n=clone(s),t=n.t[i];
    switch(op){
      case 'submit':
        if(t[0]!=='new'||s.permit===0||(s.stop&&mut!=='lateSubmit'))return null;
        t[0]='q'+j;t[1]=1;n.permit--;break;
      case 'check':
        if(s.pre||s.stop||s.t.some(t=>t[0]==='run'))return null;
        n.pre=true;break;
      case 'miss':if(!s.pre)return null;n.pre=false;break;
      case 'claim':
        if(!queued(t[0])||(!s.pre&&mut!=='uncheckedClaim')||s.t.some(t=>t[0]==='run'))return null;
        n.pre=false;t[0]='run';n.permit++;break;
      case 'run':
        if(t[0]!=='run')return null;t[0]='ran';t[2]++;break;
      case 'start':
        if(s.c[i]!==0)return null;n.stop=true;n.c[i]=1;break;
      case 'remove':{
        const u=n.t[j];
        if(s.c[i]<1||s.c[i]>2||u[0]!=='q'+(s.c[i]-1))return null;
        u[0]='h'+i;n.permit+=mut==='doubleRefund'?2:1;break;
      }
      case 'advance':
        if(s.c[i]<1||s.c[i]>2||(s.t.some(t=>t[0]==='q'+(s.c[i]-1))&&mut!=='skipQueue'))return null;
        n.c[i]++;break;
      case 'receipt':{
        const u=n.t[j];
        if(s.c[i]===0||(!held(u[0],i)&&!(mut==='foreignReceipt'&&held(u[0],1-i))&&!(mut==='duplicateReceipt'&&returned(u[0],i))))return null;
        u[0]='r'+i;u[2]++;break;
      }
      case 'done':
        if(s.c[i]!==3||(s.t.some(t=>held(t[0],i))&&mut!=='earlyReturn'))return null;
        n.c[i]=4;break;
      default:throw Error(op);
    }return n;
  }
  function invariant(s){
    if(s.permit!==2-s.t.filter(t=>queued(t[0])).length||s.permit<0||s.permit>2)return 'queue permit conservation';
    if(s.t.filter(t=>t[0]==='run').length>1)return 'exclusive worker claim';
    for(const t of s.t){
      const p=t[0],terminal=p==='ran'||returned(p,0)||returned(p,1);
      if(t[1]!==Number(p!=='new')||t[1]!==Number(queued(p)||p==='run'||held(p,0)||held(p,1))+t[2]||t[2]!==Number(terminal))return 'task identity and exactly-once receipt';
      for(let j=0;j<2;j++)if((held(p,j)||returned(p,j))&&s.c[j]===0)return 'receipt without caller';
    }
    for(let j=0;j<2;j++){
      if(s.c[j]>=2&&s.t.some(t=>t[0]==='q0')||s.c[j]>=3&&s.t.some(t=>t[0]==='q1'))return 'queue behind caller cursor';
      if(s.c[j]===4&&s.t.some(t=>held(t[0],j)))return 'caller returned before own receipt';
    }
    return '';
  }
  function edge(s,a,n){
    if(a[0]==='submit'&&s.stop)return 'late admission';
    if(a[0]==='claim'&&!s.pre)return 'claim without precheck';
    if(a[0]==='receipt'&&!held(s.t[a[2]][0],a[1]))return 'receipt owner mismatch';
    return invariant(n);
  }
  const seen=new Set([key(initial)]),q=[[initial,[]]];
  const covers={bothStarted:false,bothHold:false,otherDebtAfterReturn:false,precheckedAfterStop:false,bothReturned:false,fullQueue:false,splitQueue:false};
  let checks=0,edges=0;
  for(let k=0;k<q.length;k++){
    const [s,trace]=q[k];
    const err=invariant(s);if(err)return {violation:err,trace};
    if(s.c.every(x=>x>0))covers.bothStarted=true;
    if(s.t.some(t=>held(t[0],0))&&s.t.some(t=>held(t[0],1)))covers.bothHold=true;
    if(s.c.some((v,i)=>v===4&&s.t.some(t=>held(t[0],1-i))))covers.otherDebtAfterReturn=true;
    if(s.c.every(x=>x===4))covers.bothReturned=true;
    if(s.permit===0)covers.fullQueue=true;
    if(s.t.some(t=>t[0]==='q0')&&s.t.some(t=>t[0]==='q1'))covers.splitQueue=true;
    for(const a of actions){checks++;const n=step(s,a);if(!n)continue;edges++;
      const why=edge(s,a,n);if(why)return {violation:why,trace:[...trace,a]};
      if(a[0]==='claim'&&s.stop)covers.precheckedAfterStop=true;
      const id=key(n);if(!seen.has(id)){seen.add(id);q.push([n,[...trace,a]])}
    }
  }return {states:q.length,checks,edges,covers};
}
const baseline=verify();
if(baseline.violation||!Object.values(baseline.covers).every(Boolean))throw Error(JSON.stringify(baseline));
const controls={lateSubmit:'late admission',uncheckedClaim:'claim without precheck',doubleRefund:'queue permit conservation',skipQueue:'queue behind caller cursor',foreignReceipt:'receipt owner mismatch',duplicateReceipt:'receipt owner mismatch',earlyReturn:'caller returned before own receipt'};
const mutants={};for(const [name,expected] of Object.entries(controls)){const result=verify(name);if(result.violation!==expected)throw Error(name+' '+JSON.stringify(result));mutants[name]=result;}
console.log('CONCURRENT_STOP_CALLERS_MODEL_PASS '+JSON.stringify({baseline,mutants}));
