// Abstract reference only: no production, weak-memory or persistence refinement.
function verifyFiniteIssuer() {
  const check = (condition, message) => { if (!condition) throw Error(message); };
  const bit = n => 1 << (n - 1);
  const summary = {states:0,transitions:0,allocate:0,retire:0,denied:0,stutter:0,mutants:{wrap:0,rewind:0,ignoreAuth:0,ignoreEmpty:0,capacityBlocksRetire:0,clearOther:0}};
  const mutantNames = Object.keys(summary.mutants);
  // Dense frontier and active bitset implement the finite transition relation.
  function transition(cap, f, active, op, target, auth, empty, mutant = "") {
    if (op === "allocate") {
      if (f < cap) return [f + 1, active | bit(f + 1), f + 1];
      if (mutant === "wrap") return [f, active | bit(1), 1];
    }
    if (op === "retire" && target >= 1 && target <= f &&
        (active & bit(target)) !== 0 &&
        (auth || mutant === "ignoreAuth") && (empty || mutant === "ignoreEmpty") &&
        (mutant !== "capacityBlocksRetire" || f < cap)) {
      return [mutant === "rewind" ? f - 1 : f,
              mutant === "clearOther" ? 0 : active & ~bit(target), 0];
    }
    return [f,active,0];
  }
  // Independent history oracle: all identities ever issued, and an active set.
  function oracle(cap, f, active, op, target, auth, empty) {
    const issued = Array.from({length:f}, (_,i)=>i+1);
    const live = new Set(issued.filter(id=>(active & bit(id))!==0));
    let fresh = 0, outcome = "denied";
    if (op === "allocate" && issued.length < cap) {
      fresh = issued.length === 0 ? 1 : Math.max(...issued)+1;
      check(!issued.includes(fresh), "reused historical issuer");
      issued.push(fresh); live.add(fresh); outcome = "allocate";
    } else if (op === "retire" && live.has(target) && auth && empty) {
      live.delete(target); outcome = "retire";
    } else if (op === "stutter") outcome = "stutter";
    return {result:[issued.length,[...live].reduce((m,id)=>m|bit(id),0),fresh],outcome};
  }
  const same = (a,b) => a.every((x,i)=>x===b[i]);
  for(let cap=1;cap<=8;cap++) for(let f=0;f<=cap;f++) for(let active=0;active<(1<<f);active++) {
    summary.states++;
    const ops = [["allocate",0,false,false],["stutter",0,false,false]];
    for(let target=0;target<=cap+1;target++) for(const auth of [false,true]) for(const empty of [false,true]) ops.push(["retire",target,auth,empty]);
    for(const [op,target,auth,empty] of ops) {
      const actual = transition(cap,f,active,op,target,auth,empty);
      const expected = oracle(cap,f,active,op,target,auth,empty);
      check(same(actual,expected.result),"oracle mismatch");
      const [nf,na,id] = actual;
      check(f<=nf && nf<=cap && na>=0 && na<(1<<nf),"frontier/active invariant");
      check((na & ((1<<f)-1) & ~active)===0,"retired issuer resurrected");
      check(id===0 || (id===nf && nf===f+1 && (na&bit(id))!==0),"fresh issuer invariant");
      if(expected.outcome==="denied" || expected.outcome==="stutter") check(same(actual,[f,active,0]),"denial mutated state");
      summary.transitions++; summary[expected.outcome]++;
      for(const mutant of mutantNames) if(!same(transition(cap,f,active,op,target,auth,empty,mutant),expected.result)) summary.mutants[mutant]++;
    }
  }
  for(const mutant of mutantNames) check(summary.mutants[mutant]>0,"undetected mutant: "+mutant);
  check(summary.transitions===summary.allocate+summary.retire+summary.denied+summary.stutter,"unclassified transitions");
  return summary;
}
console.log(JSON.stringify(verifyFiniteIssuer()));
