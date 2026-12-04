//! Bit-precise harness for the actual shared source module.
//! No allocator/loan authority is asserted by these arithmetic properties.
#[path="../src/index_loan_ranges_v1.rs"]
mod geometry;
use geometry::{ArrayLayout, IndexRange, RangeError};
const CAP:u128=1u128<<32;

#[kani::proof]
fn checked_layout_admission() {
    let base:u64=kani::any();
    let count:u64=kani::any();
    let stride:u64=kani::any();
    let off:u64=kani::any();
    let width:u64=kani::any();
    // u64*u64+u64 always fits u128; independent widened reference.
    let expected=count!=0 && stride!=0 && width!=0 &&
        u128::from(off)+u128::from(width)<=u128::from(stride) &&
        u128::from(base)+u128::from(count)*u128::from(stride)<=CAP;
    let actual=ArrayLayout::new(base,count,stride,off,width);
    assert_eq!(actual.is_ok(),expected);
    if !expected { assert_eq!(actual,Err(RangeError::InvalidLayout)); }
    kani::cover!(actual.is_ok());
    kani::cover!(actual.is_err());
}

#[kani::proof]
fn admitted_field_geometry() {
    let base:u64=kani::any();
    let count:u64=kani::any();
    let stride:u64=kani::any();
    let off:u64=kani::any();
    let width:u64=kani::any();
    let index:u64=kani::any();
    if let Ok(layout)=ArrayLayout::new(base,count,stride,off,width) {
        if index>=count {
            assert_eq!(layout.field_bytes(index),Err(RangeError::InvalidIndexRange));
        } else {
            let (lo,hi)=layout.field_bytes(index).unwrap();
            let ref_lo=u128::from(base)+u128::from(index)*u128::from(stride)+u128::from(off);
            assert_eq!(u128::from(lo),ref_lo);
            assert_eq!(u128::from(hi),ref_lo+u128::from(width));
            assert!(lo<hi && u128::from(hi)<=CAP);
            kani::cover!(u128::from(hi)==CAP);
        }
    }
}

#[kani::proof]
fn range_disjointness_matches_byte_footprints() {
    let base:u64=kani::any();
    let count:u64=kani::any();
    let stride:u64=kani::any();
    let off:u64=kani::any();
    let width:u64=kani::any();
    let a=IndexRange{lo:kani::any(),hi:kani::any()};
    let b=IndexRange{lo:kani::any(),hi:kani::any()};
    let i:u64=kani::any();let j:u64=kani::any();
    if let Ok(layout)=ArrayLayout::new(base,count,stride,off,width) {
        let valid=a.lo<a.hi && a.hi<=count && b.lo<b.hi && b.hi<=count;
        let answer=layout.ranges_disjoint(a,b);
        if !valid {
            assert_eq!(answer,Err(RangeError::InvalidIndexRange));
        } else if answer.unwrap() {
            if a.lo<=i && i<a.hi && b.lo<=j && j<b.hi {
                let x=layout.field_bytes(i).unwrap();
                let y=layout.field_bytes(j).unwrap();
                assert!(x.1<=y.0 || y.1<=x.0);
            }
        } else {
            let k=a.lo.max(b.lo);
            assert!(a.lo<=k && k<a.hi && b.lo<=k && k<b.hi);
            let (lo,hi)=layout.field_bytes(k).unwrap();
            assert!(lo<hi);
        }
    }
}
