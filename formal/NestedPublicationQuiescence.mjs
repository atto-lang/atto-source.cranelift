// Bounded reference for successful nested submission accounting, two parents and two children.
// No Java/backend refinement, memory-model, rejection, cancellation or liveness claim.
function verifyNestedQuiescence(){
 const initial={parents:[0,0],children:[0,0],joined:[false,false],outstanding:0};
 // Parent: 0 not reserved, 1 reserved, 2 published, 3 nested reserved, 4 nested published, 5 completed.
 // Child: 0 absent, 1 reserved, 2 published, 3 completed.
 const actions=[...([0,1].flatMap(i=>["reserve","publish","join","reserveChild","publishChild","finishChild","finishParent"].map(op=>({i,op}))))];
 function step(s,a,m=""){
  const t={parents:[...s.parents],children:[...s.children],joined:[...s.joined],outstanding:s.outstanding},i=a.i,p=s.parents[i],c=s.children[i];
  switch(a.op){
   case "reserve":if(p!==0)return null;t.parents[i]=1;t.outstanding++;break;
   case "publish":if(p!==1)return null;t.parents[i]=2;break;
   case "join":if(p<2||s.joined[i])return null;t.joined[i]=true;break;
   case "reserveChild":if(p!==2||c!==0)return null;t.parents[i]=3;t.children[i]=1;if(m!=="lateChildReserve")t.outstanding++;break;
   case "publishChild":if(p!==3||c!==1)return null;t.parents[i]=4;t.children[i]=2;if(m==="lateChildReserve")t.outstanding++;break;
   case "finishChild":if(c!==2)return null;t.children[i]=3;t.outstanding--;break;
   case "finishParent":if(p!==4&&!(m==="earlyParentFinish"&&p===2))return null;t.parents[i]=5;t.outstanding--;break;
   default:throw Error("unknown action");
  }
  return t;
 }
 function error(s,m){
  const count=s.parents.filter(x=>x>=1&&x<=4).length+s.children.filter(x=>x===1||x===2).length;
  if(s.outstanding!==count||s.outstanding<0)return "reservation conservation";
  const observed=s.outstanding===0&&(m==="ignoreJoin"||s.joined.every(Boolean));
  if(observed&&(!s.parents.every(x=>x===5)||!s.children.every(x=>x===3)))return "false quiescence";
  return "";
 }
 function explore(m=""){
  const q=[{s:initial,trace:[]}],seen=new Set([JSON.stringify(initial)]);let edges=0;
  const covers={bothParents:false,childFinishesFirst:false,parentFinishesFirst:false,joinedWithWork:false,quiescent:false};
  for(let k=0;k<q.length;k++){const {s,trace}=q[k];const why=error(s,m);if(why)return {why,trace};
   if(s.parents.every(x=>x>=1&&x<=4))covers.bothParents=true;
   if(s.children.some((x,i)=>x===3&&s.parents[i]===4))covers.childFinishesFirst=true;
   if(s.parents.some((x,i)=>x===5&&s.children[i]===2))covers.parentFinishesFirst=true;
   if(s.joined.every(Boolean)&&s.outstanding>0)covers.joinedWithWork=true;
   if(s.joined.every(Boolean)&&s.outstanding===0)covers.quiescent=true;
   for(const a of actions){const t=step(s,a,m);if(!t)continue;edges++;const key=JSON.stringify(t);if(!seen.has(key)){seen.add(key);q.push({s:t,trace:[...trace,a]});}}
  }return {states:q.length,edges,covers};
 }
 const reference=explore();if(reference.why||!Object.values(reference.covers).every(Boolean))throw Error("reference or coverage failed");
 const mutants=Object.fromEntries(["lateChildReserve","earlyParentFinish","ignoreJoin"].map(m=>[m,explore(m)]));
 if(Object.values(mutants).some(m=>!m.why))throw Error("surviving mutant");
 return {reference,mutants};
}
console.log(JSON.stringify(verifyNestedQuiescence()));
