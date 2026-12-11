//! Exhaustive aggregate STOP model; no scheduler/runtime refinement claim.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct State {
    q: i32, r: i32, d: i32, o: i32, done: i32, retired: i32,
    w: i32, p: i32, returned: bool,
}
impl State {
    fn valid(self, a: i32, capacity: i32, carriers: i32) -> bool {
        [self.q,self.r,self.d,self.o,self.done,self.retired,self.w,self.p]
            .iter().all(|&v| v >= 0)
            && self.q <= capacity && self.w <= carriers && self.r+self.p <= self.w
            && self.q+self.r+self.d+self.o+self.done+self.retired == a
            && (!self.returned || (self.q == 0 && self.d == 0))
    }
    fn rank(self) -> i32 {
        2*self.q+self.r+self.d+self.o+self.w+self.p+if self.returned {0} else {1}
    }
    fn physical(self) -> bool { self.q+self.r+self.d+self.o+self.w+self.p == 0 }
    fn edges(self) -> [(bool, State); 9] {
        let s = self;
        [
            (s.q>0 && s.p>0, Self {q:s.q-1,r:s.r+1,p:s.p-1,..s}),
            (s.q>0 && !s.returned, Self {q:s.q-1,d:s.d+1,..s}),
            (s.q>0, Self {q:s.q-1,o:s.o+1,..s}),
            (s.d>0, Self {d:s.d-1,retired:s.retired+1,..s}),
            (s.o>0, Self {o:s.o-1,retired:s.retired+1,..s}),
            (s.r>0, Self {r:s.r-1,done:s.done+1,..s}),
            (s.p>0, Self {p:s.p-1,..s}),
            (s.w>s.r+s.p, Self {w:s.w-1,..s}),
            (!s.returned && s.q==0 && s.d==0, Self {returned:true,..s}),
        ]
    }
}
fn main() {
    let mut states=0u64;
    let mut transitions=0u64;
    let mut returned_not_physical=0u64;
    let mut kinds=[0u64;9];
    let mut tight_profiles=0u64;
    let mut max_rank=0;
    for a in 0i32..=8 {
        for capacity in 1i32..=4 {
            for carriers in 1i32..=4 {
                let bound=a+a.min(capacity)+2*carriers+1;
                let mut profile_max=0;
                for q in 0..=a.min(capacity) {
                    for r in 0..=a-q {
                        for d in 0..=a-q-r {
                            for o in 0..=a-q-r-d {
                                for done in 0..=a-q-r-d-o {
                                    let retired=a-q-r-d-o-done;
                                    for w in r..=carriers {
                                        for p in 0..=w-r {
                                            for returned in [false,true] {
                                                let s=State{q,r,d,o,done,retired,w,p,returned};
                                                if !s.valid(a,capacity,carriers) { continue; }
                                                states+=1;
                                                let rank=s.rank();
                                                assert!(rank>=0 && rank<=bound,"rank bound: {s:?}");
                                                profile_max=profile_max.max(rank);
                                                max_rank=max_rank.max(rank);
                                                let edges=s.edges();
                                                assert_eq!(edges.iter().any(|e|e.0),rank>0,"progress: {s:?}");
                                                assert_eq!(rank==0,s.physical()&&returned,"terminal: {s:?}");
                                                assert!(!s.physical()||done+retired==a,"conservation: {s:?}");
                                                if returned&&!s.physical(){returned_not_physical+=1;}
                                                for (index,(enabled,t)) in edges.iter().copied().enumerate(){
                                                    if !enabled {continue;}
                                                    transitions+=1;
                                                    kinds[index]+=1;
                                                    assert!(t.valid(a,capacity,carriers),"invariant: {s:?} -> {t:?}");
                                                    assert_eq!(rank-t.rank(),if index==0{2}else{1},"rank decrement: {s:?} -> {t:?}");
                                                    assert!(!s.physical()||t.physical(),"physical stability");
                                                    assert!(!returned||t.returned,"return stability");
                                                    assert!(t.q<=q,"late publication");
                                                }
                                                // Select a claim-free enabled successor to attain the exact bound.
                                                let mut cursor=s;
                                                let mut length=0;
                                                while cursor.rank()>0 {
                                                    cursor=cursor.edges().iter().skip(1).find(|e|e.0)
                                                        .expect("constructive unit-decrement successor").1;
                                                    length+=1;
                                                    assert!(length<=rank,"constructive path exceeded rank");
                                                }
                                                assert_eq!(length,rank,"constructive exact length: {s:?}");
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                assert_eq!(profile_max,bound,"tight bound for ({a},{capacity},{carriers})");
                tight_profiles+=1;
            }
        }
    }
    assert_eq!((states,transitions,returned_not_physical),(255826,995310,35716),"enumeration census");
    assert!(kinds.iter().all(|&n|n>0),"transition coverage");
    assert_eq!((tight_profiles,max_rank),(144,21));
    println!("BOUNDED_STOP_PASS states={states} transitions={transitions} returned_not_physical={returned_not_physical} tight_profiles={tight_profiles} max_rank={max_rank} kinds={kinds:?} ABSTRACT_ONLY");
}
