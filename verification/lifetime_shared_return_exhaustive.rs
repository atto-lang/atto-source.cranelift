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
