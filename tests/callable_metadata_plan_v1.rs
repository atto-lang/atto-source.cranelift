// Run the host-only reference module's unit tests through Cargo integration.
// Not wired to the compiler parser or guest ABI.
#[path = "../src/callable_metadata_plan_v1.rs"]
mod callable_metadata_plan_v1;

use callable_metadata_plan_v1::{build, Error, Item, Slot, Type, CAP};

#[test]
fn all_ordered_subsets_and_late_denials() {
    const NAMES: [&str; CAP] = ["s0","s1","s2","s3","s4","s5","s6","s7","s8","s9","s10","s11","s12","s13","s14","s15"];
    const ACTIVE: [usize; 8] = [0,2,4,6,9,11,13,15];
    const TYPES: [Type;3] = [Type::I64, Type::Boolean, Type::String];
    fn visit(order: &mut Vec<usize>, mask: u32, counts: &mut [usize;3]) {
        counts[0] += 1;
        let mut schema: [Slot<'_>; CAP] = std::array::from_fn(|j| Slot {
            name: NAMES[j], ty: TYPES[j%3], has_default: true
        });
        let mut items: Vec<_> = order.iter().map(|&j| Item {name:NAMES[j], ty:TYPES[j%3]}).collect();
        fn verify(result: Result<callable_metadata_plan_v1::Plan,Error>, expected: Option<Error>,
                  order:&[usize],mask:u32,counts:&mut [usize;3]) {
            counts[1]+=1;
            if let Some(err)=expected {counts[2]+=1; assert_eq!(result,Err(err));}
            else {
                let p=result.unwrap();
                assert_eq!(p.source_to_slot(),order);
                assert_eq!(p.default_mask(),65535^mask);
            }
        }
        verify(build(&schema,&items,&["args"]),None,order,mask,counts);
        schema[0].has_default=false; schema[15].has_default=false;
        verify(build(&schema,&items,&["args"]),if mask&0x8001==0x8001 {None} else {Some(Error::Missing)},order,mask,counts);
        schema[0].has_default=true; schema[15].has_default=true;
        items.push(Item{name:"unknown",ty:Type::I64});
        verify(build(&schema,&items,&["args"]),Some(Error::Unknown),order,mask,counts);
        items.pop();
        if let Some(&j)=order.last() {
            let first=items[0];items.push(first);
            verify(build(&schema,&items,&["args"]),Some(Error::Duplicate),order,mask,counts);
            items.pop();
            items.last_mut().unwrap().ty=TYPES[(j+1)%3];
            verify(build(&schema,&items,&["args"]),Some(Error::Type),order,mask,counts);
        }
        for j in ACTIVE {
            let bit=1u32<<j;
            if mask&bit==0 {order.push(j);visit(order,mask|bit,counts);order.pop();}
        }
    }
    let mut counts=[0;3];
    visit(&mut Vec::new(),0,&mut counts);
    assert_eq!(counts,[109601,548003,354244]);
    println!("METADATA_CRANELIFT_PERMUTATION {:?}",counts);
}
