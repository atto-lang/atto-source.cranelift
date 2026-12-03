// Concrete temporal heap versus a small independent lifecycle automaton.
// No mocked allocator and no unsafe access to implementation state.
#[path="../src/actor_slab_heap.rs"] mod actor_slab_heap;
#[path="../src/actor_slab_temporal_heap.rs"] mod actor_slab_temporal_heap;
use actor_slab_heap::Config;
use actor_slab_temporal_heap::{TemporalHeap,Lease,Mode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Loan { Read, Write }
#[derive(Debug)]
struct Model { open:bool, live:bool, draining:bool, loans:Vec<Loan> }
impl Model {
    fn settle(&mut self) {
        if self.draining && self.loans.is_empty(){self.live=false;}
    }
    fn admit(&self,mode:Loan)->bool{
        self.open && self.live && !self.draining && self.loans.len()<2 &&
        !self.loans.contains(&Loan::Write) && (mode==Loan::Read || self.loans.is_empty())
    }
}
#[test]
fn exhaustive_five_operation_lifecycle() {
    const RADIX:usize=7;
    const DEPTH:u32=5;
    let mut checked=0usize;
    for mut sequence in 0..RADIX.pow(DEPTH) {
        let mut config=Config::new(65536,65536);
        config.commit_granule=4096;config.handle_capacity=2;config.handle_generation_bits=2;
        let heap=TemporalHeap::new(config,2,2).unwrap();
        let h=heap.allocate(1).unwrap();
        let mut model=Model{open:true,live:true,draining:false,loans:Vec::new()};
        let mut leases:Vec<Lease>=Vec::new();
        for _ in 0..DEPTH {
            let op=sequence%RADIX;sequence/=RADIX;
            match op {
                0|1=>{
                    let mode=if op==0{Loan::Read}else{Loan::Write};
                    let expected=model.admit(mode);
                    let actual=heap.acquire(&h,if op==0{Mode::Read}else{Mode::Write});
                    assert_eq!(actual.is_ok(),expected,"acquire {mode:?} {model:?}");
                    if let Ok(lease)=actual{model.loans.push(mode);leases.push(lease);}
                }
                2|3=>{
                    if !leases.is_empty(){
                        let index=if op==2{0}else{leases.len()-1};
                        drop(leases.remove(index));model.loans.remove(index);model.settle();
                    }
                }
                4=>{
                    let expected=model.open&&model.live&&!model.draining;
                    assert_eq!(heap.destroy(&h).is_ok(),expected,"destroy {model:?}");
                    if expected{model.draining=true;model.settle();}
                }
                5=>{
                    heap.stop().unwrap();model.open=false;model.draining=true;model.settle();
                }
                6=>{
                    for (lease,mode) in leases.iter_mut().zip(&model.loans){
                        assert_eq!(lease.read(0).unwrap(),0);
                        assert!(lease.read(1).is_err());
                        assert_eq!(lease.write(0,0).is_ok(),*mode==Loan::Write);
                        assert!(lease.write(1,0).is_err());
                    }
                }
                _=>unreachable!(),
            }
            assert_eq!(heap.counts().unwrap(),(model.open,usize::from(model.live),model.loans.len()),"op {op} {model:?}");
            checked+=1;
        }
        drop(leases);model.loans.clear();model.settle();
        assert_eq!(heap.counts().unwrap(),(model.open,usize::from(model.live),0));
        heap.stop().unwrap();
        assert_eq!(heap.counts().unwrap(),(false,0,0));
    }
    assert_eq!(checked,84035);
    println!("TEMPORAL_CONCRETE_LIFECYCLE sequences=16807 transitions={checked}");
}
