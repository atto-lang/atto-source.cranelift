// Independent bounded startup rollback reference; three carriers, one start-lock owner.
// Atomic abstract steps; not a JVM memory-model or thread-factory implementation proof.
// Slot states U unattempted, R reserved, L started/live, E exited, A abandoned.
function explore(mut='') {
  const N=3,initial={mode:0,gate:false,lock:0,p:['U','U','U'],live:0,debt:N,accepted:false};
  // mode 0 running, 1 graceful, 2 STOP; lock 0 idle, 1 startup, 2 closed.
  const actions=[['begin'],['grace'],['stop'],['close'],['publish'],['admit'],
    ...Array.from({length:N},(_,i)=>['reserve','start','factoryFail','startFail','exit'].map(op=>[op,i])).flat()];
  const clone=s=>({...s,p:s.p.slice()});
  const started=p=>p==='L'||p==='E';
  const active=p=>p==='L'||p==='R';
  const key=JSON.stringify;
  function step(s,a){
    const [op,i]=a,n=clone(s);
    const next=s.p.findIndex(p=>!started(p));
    function rollback(){
      n.lock=2;n.mode=2;
      for(let j=0;j<N;j++)if(n.p[j]==='U'||n.p[j]==='R'){
        if(n.p[j]==='R'&&mut!=='leakReservation')n.live--;
        n.p[j]='A';if(mut!=='leakLatch')n.debt--;
      }
    }
    switch(op){
      case 'begin':
        if(s.lock!==0)return null;n.lock=1;break;
      case 'grace':
        if(s.mode!==0)return null;n.mode=1;break;
      case 'stop':
        if(s.mode===2)return null;n.mode=2;break;
      case 'close':
        if(s.mode===0||s.lock!==0)return null;n.lock=2;
        for(let j=0;j<N;j++){n.p[j]='A';n.debt--;}break;
      case 'reserve':
        if(s.lock!==1||i!==next||s.p[i]!=='U')return null;
        n.p[i]='R';if(mut!=='missingReservation')n.live++;break;
      case 'start':
        if(s.lock!==1||i!==next||s.p[i]!=='R')return null;
        n.p[i]='L';break;
      case 'factoryFail':
        if(s.lock!==1||i!==next||s.p[i]!=='U')return null;rollback();break;
      case 'startFail':
        if(s.lock!==1||i!==next||s.p[i]!=='R')return null;rollback();break;
      case 'exit':
        if(s.mode===0||s.p[i]!=='L')return null;
        n.p[i]='E';n.live--;n.debt-=mut==='doubleExit'?2:1;break;
      case 'publish':
        if(s.lock!==1||(!s.p.every(started)&&mut!=='prematurePublish'))return null;
        n.lock=2;if(s.mode===0||mut==='publishAfterStop')n.gate=true;break;
      case 'admit':
        if(s.accepted||((!s.gate||s.mode!==0)&&mut!=='unguardedAdmission'))return null;
        n.accepted=true;break;
      default:throw Error(op);
    }return n;
  }
  function invariant(s){
    if(s.live!==s.p.filter(active).length||s.live<0||s.live>N)return 'physical reservation conservation';
    if(s.debt!==s.p.filter(p=>p==='U'||active(p)).length||s.debt<0||s.debt>N)return 'termination latch conservation';
    if(s.gate&&(s.lock!==2||!s.p.every(started)))return 'premature publication';
    if(s.accepted&&!s.gate)return 'admission before publication';
    if(s.lock===2&&s.p.some(p=>p==='U'||p==='R'))return 'closed startup has outstanding unstarted slot';
    return '';
  }
  function violation(s,a,n){
    if(a[0]==='publish'&&s.mode!==0&&n.gate&&!s.gate)return 'publication after shutdown';
    if(a[0]==='admit'&&(!s.gate||s.mode!==0))return 'admission without running gate';
    return invariant(n);
  }
  const q=[[initial,[]]],seen=new Set([key(initial)]);
  const covers={success:false,admitted:false,stopBeforeStart:false,stopDuringReservation:false,
    factoryPartialFailure:false,startPartialFailure:false,exitBeforePublish:false,closedZero:false};
  let checks=0,edges=0;
  for(let k=0;k<q.length;k++){
    const [s,tr]=q[k],err=invariant(s);if(err)return {violation:err,trace:tr};
    if(s.gate)covers.success=true;
    if(s.accepted)covers.admitted=true;
    if(s.mode===2&&s.lock===2&&s.p.every(p=>p==='A'))covers.stopBeforeStart=true;
    if(s.mode===2&&s.p.includes('R'))covers.stopDuringReservation=true;
    if(s.lock===1&&s.p.includes('E'))covers.exitBeforePublish=true;
    if(s.lock===2&&s.debt===0)covers.closedZero=true;
    for(const a of actions){checks++;const n=step(s,a);if(!n)continue;edges++;
      const why=violation(s,a,n);if(why)return {violation:why,trace:[...tr,a]};
      if(a[0]==='factoryFail'&&s.p.some(started))covers.factoryPartialFailure=true;
      if(a[0]==='startFail'&&s.p.some(started))covers.startPartialFailure=true;
      const id=key(n);if(!seen.has(id)){seen.add(id);q.push([n,[...tr,a]])}
    }
  }return {states:q.length,checks,edges,covers};
}
const baseline=explore();
if(baseline.violation||!Object.values(baseline.covers).every(Boolean))throw Error(JSON.stringify(baseline));
const expected={leakReservation:'physical reservation conservation',missingReservation:'physical reservation conservation',leakLatch:'termination latch conservation',doubleExit:'termination latch conservation',prematurePublish:'premature publication',publishAfterStop:'publication after shutdown',unguardedAdmission:'admission without running gate'};
const mutants={};
for(const [m,why] of Object.entries(expected)){const v=explore(m);if(v.violation!==why)throw Error(m+' '+JSON.stringify(v));mutants[m]=v;}
console.log('CARRIER_STARTUP_ROLLBACK_MODEL_PASS '+JSON.stringify({baseline,mutants}));
