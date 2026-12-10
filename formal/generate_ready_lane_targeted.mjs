// Directed independent queue oracle. Each scenario drains all actors before reuse.
const a=Array.from({length:8},()=>({g:0,p:0,l:0,m:0})),q=Array.from({length:4},()=>[]),counts=Array(6).fill(0),reject=Array(6).fill(0);
let rows=0;
function step(op,id,g,from,to){
 const x=a[id],src=q[from],dst=q[to];
 if(op===0){if(!x||!src||x.p||src.length===2)return 0;x.g++;x.p=1;x.l=from;x.m=0;src.push(id);return x.g;}
 if(op===5){if(!src||!src.length)return 0;const i=src.at(-1);return a[i].g*16+i+1;}
 if(!x||!g||g!==x.g)return 0;
 if(op===4){if(x.p!==2||x.l!==from)return 0;x.p=0;return 1;}
 if(x.p!==1)return 0;
 if(op===3){q[x.l].splice(q[x.l].indexOf(id),1);x.p=0;return 1;}
 if(!src||x.l!==from)return 0;
 if(op===2){if(src[0]!==id)return 0;src.shift();x.p=2;return 1;}
 if(!dst||from===to||Math.floor(from/2)!==Math.floor(to/2)||src.at(-1)!==id||dst.length===2||x.m===2)return 0;
 src.pop();dst.push(id);x.l=to;x.m++;return 1;
}
function emit(op,id,g,from,to,want){
 const r=step(op,id,g,from,to);
 if(Boolean(r)!==want)throw Error('target expectation '+rows);
 (r?counts:reject)[op]++;rows++;
 console.log(op,id,g,from,to,r);
 if(q.some(x=>x.length>2)||new Set(q.flat()).size!==q.flat().length||a.some((x,i)=>x.p===1?!q[x.l].includes(i):q.flat().includes(i)))throw Error('invariant');
 return r;
}
for(let i=0;i<2000;i++){
 const l=(i%2)*2,h=l+1,[x,y,z,w]=[i%8,(i+1)%8,(i+2)%8,(i+3)%8];
 const gx=emit(0,x,0,l,0,true),gy=emit(0,y,0,l,0,true),gz=emit(0,z,0,h,0,true),gw=emit(0,w,0,h,0,true);
 emit(0,x,0,l,0,false);
 emit(5,0,0,l,0,true);emit(5,0,0,h,0,true);
 emit(1,y,gy,l,h,false); // full destination must not spend budget
 emit(1,x,gx,l,h,false); // non-tail
 emit(1,y,gy,l,(h+2)%4,false); // other domain
 emit(3,w,gw,0,0,true);
 emit(1,y,gy,l,h,true);
 emit(2,y,gy,h,0,false); // cannot overtake z
 emit(2,z,gz,h,0,true);emit(4,z,gz,h,0,true);
 emit(1,y,gy,h,l,true);
 emit(1,y,gy,l,h,false); // migration limit
 emit(2,x,gx,l,0,true);emit(4,x,gx,l,0,true);
 emit(2,y,gy,l,0,true);emit(4,y,gy,l,0,true);
 const next=emit(0,y,0,h,0,true);
 emit(3,y,gy,0,0,false);emit(2,y,gy,h,0,false);
 emit(4,y,next,h,0,false); // ready is not running
 emit(1,y,next,h,l,true);emit(3,y,next,0,0,true);
 emit(5,0,0,l,0,false);emit(5,0,0,h,0,false);
 if(a.some(x=>x.p)||q.some(x=>x.length))throw Error('not drained');
}
if(rows!==58000||counts.join(',')!=='10000,6000,6000,4000,6000,4000'||reject.join(',')!=='2000,8000,4000,2000,2000,4000')throw Error('coverage');
console.error('TARGETED_TRACE_PASS rows='+rows+' positive='+counts.join(',')+' rejected='+reject.join(','));
