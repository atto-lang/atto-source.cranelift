// Independent finite assignment oracle for the actual host solver's shared-return API.
// This intentionally does not use graph reachability or solver propagation.
#[path = "../src/lifetime_regions_v1.rs"]
mod lifetime_regions_v1;
use lifetime_regions_v1::{instantiate_shared_return, CallLifetimeError, InputLoanRegion,
    InstantiatedSharedReturn, RegionError, SharedReturnSignature};

fn bit(a: u8, i: usize) -> bool { a & (1 << i) != 0 }

#[test]
fn every_three_binder_two_input_signature() {
    let pairs = [(0,1),(0,2),(1,0),(1,2),(2,0),(2,1)];
    let (mut cases,mut accepted,mut infeasible,mut unproven,mut coincident_masks)=(0u64,0u64,0u64,0u64,0u64);
    for graph in 0..64 {
        let edges: Vec<_> = pairs.iter().enumerate().filter(|(i,_)| graph & (1<<i)!=0).map(|(_,e)|*e).collect();
        let candidates: Vec<u8>=(0..8).filter(|&a|edges.iter().all(|&(x,y)| !bit(a,y)||bit(a,x))).collect();
        for first in 0..3 { for second in 0..3 { for result in 0..3 {
            let bindings=[first,second];
            for origins in [&[0usize][..],&[1usize][..],&[0usize,1][..]] {
                let universally_valid=origins.iter().all(|&slot|candidates.iter().all(|&a|!bit(a,result)||bit(a,bindings[slot])));
                let sig=SharedReturnSignature{binders:3,input_binders:&bindings,result_binder:result,result_origins:origins,outlives:&edges};
                for points in [1u32,2] {
                    let range=1u64<<points;
                    for a in 0..range { for b in 0..range { for uses in 0..range {
                        // Two-point run covers every caller upper/use mask; one-point run also varies every input lower mask.
                        let lowers=if points==1 {range} else {1};
                        for ra in 0..lowers { for rb in 0..lowers {
                            let inputs=[InputLoanRegion{required:ra,allowed:a},InputLoanRegion{required:rb,allowed:b}];
                            let expected=if !universally_valid {
                                unproven+=1;
                                if a==b && ra==rb {coincident_masks+=1;}
                                Err(CallLifetimeError::UnprovenOrigin)
                            } else {
                                let mut regions=vec![0u64;3]; let mut possible=true;
                                for point in 0..points {
                                    let mask=1u64<<point;
                                    let legal:Vec<_>=candidates.iter().copied().filter(|&v| {
                                        (uses&mask==0||bit(v,result)) &&
                                        inputs.iter().enumerate().all(|(slot,input)|{
                                            let live=bit(v,bindings[slot]);
                                            (input.required&mask==0||live) && (!live||input.allowed&mask!=0)
                                        })
                                    }).collect();
                                    if legal.is_empty(){possible=false;break;}
                                    for (i,region) in regions.iter_mut().enumerate(){
                                        if legal.iter().all(|&v|bit(v,i)){*region|=mask;}
                                    }
                                }
                                if possible {
                                    accepted+=1;
                                    Ok(InstantiatedSharedReturn{regions,original_parameter_slots:origins.iter().fold(0u64,|m,&i|m|(1<<i))})
                                }else{infeasible+=1;Err(CallLifetimeError::Region(RegionError::Infeasible))}
                            };
                            assert_eq!(instantiate_shared_return(points,&sig,&inputs,uses),expected,
                                "graph={graph} bindings={bindings:?} result={result} origins={origins:?} points={points} inputs={inputs:?} uses={uses}");
                            cases+=1;
                        }}
                    }}}
                }
            }
        }}}
    }
    assert_eq!(cases,497664);
    assert_eq!(cases,accepted+infeasible+unproven);
    assert!(accepted>0&&infeasible>0&&unproven>0&&coincident_masks>0);
    println!("shared-return cases={cases} accepted={accepted} infeasible={infeasible} unproven={unproven} coincident-mask-denials={coincident_masks}");
}

#[test]
fn full_width_origin_chain_and_admission_limits() {
    let slots: Vec<usize> = (0..64).collect();
    let chain: Vec<_> = (0..63).map(|i|(i,i+1)).collect();
    let reverse: Vec<_> = chain.iter().rev().copied().collect();
    let cut: Vec<_> = chain.iter().enumerate().filter(|(i,_)|*i!=31).map(|(_,e)|*e).collect();
    let mut args=[InputLoanRegion{required:0,allowed:u64::MAX};64];
    let sig=SharedReturnSignature{binders:64,input_binders:&slots,result_binder:63,result_origins:&slots,outlives:&chain};
    let mut cases=0;
    for p in 0..64 {
        let uses=1u64<<p;
        for e in [&chain[..],&reverse[..]] {
            let s=SharedReturnSignature{outlives:e,..sig};
            assert_eq!(instantiate_shared_return(64,&s,&args,uses),Ok(InstantiatedSharedReturn{regions:vec![uses;64],original_parameter_slots:u64::MAX}));
            cases+=1;
        }
        let broken=SharedReturnSignature{outlives:&cut,..sig};
        assert_eq!(instantiate_shared_return(64,&broken,&args,uses),Err(CallLifetimeError::UnprovenOrigin));cases+=1;
        args[0].allowed=u64::MAX^uses;
        assert_eq!(instantiate_shared_return(64,&sig,&args,uses),Err(CallLifetimeError::Region(RegionError::Infeasible)));cases+=1;
        args[0].allowed=u64::MAX;
    }
    let mut dense: Vec<_> = (0..64).flat_map(|a|(0..64).map(move |b|(a,b))).collect();
    assert_eq!(dense.len(),4096);
    let s=SharedReturnSignature{outlives:&dense,..sig};
    assert_eq!(instantiate_shared_return(64,&s,&args,u64::MAX),Ok(InstantiatedSharedReturn{regions:vec![u64::MAX;64],original_parameter_slots:u64::MAX}));cases+=1;
    dense.push((0,0));
    let oversized=SharedReturnSignature{outlives:&dense,..sig};
    assert_eq!(instantiate_shared_return(64,&oversized,&args,u64::MAX),Err(CallLifetimeError::Region(RegionError::InvalidInput)));cases+=1;
    let mut duplicate=slots.clone();duplicate[63]=0;
    let malformed=SharedReturnSignature{result_origins:&duplicate,..sig};
    assert_eq!(instantiate_shared_return(64,&malformed,&args,u64::MAX),Err(CallLifetimeError::Region(RegionError::InvalidInput)));cases+=1;
    assert_eq!(cases,259);
    println!("SHARED_RETURN_FULL_WIDTH_PASS cases=259 accepted=129 unproven=64 infeasible=64 malformed=2");
}
