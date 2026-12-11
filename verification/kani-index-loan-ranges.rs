//! Decomposed machine-level verification of the actual shared source.
//! Full-width unit-stride arithmetic and range endpoints; bounded arbitrary
//! stride/field geometry. The unrestricted nonlinear proof is separate.
#[path="../src/index_loan_ranges_v1.rs"]
mod geometry;
use geometry::{ArrayLayout, IndexRange, RangeError};
const CAP:u64=1u64<<32;

#[kani::proof]
fn unit_stride_full_width_admission() {
    let base:u64=kani::any();
    let count:u64=kani::any();
    let expected=base<=CAP && count!=0 && count<=CAP-base;
    let actual=ArrayLayout::new(base,count,1,0,1);
    assert_eq!(actual.is_ok(),expected);
    kani::cover!(actual.is_ok());
    kani::cover!(actual.is_err());
}

#[kani::proof]
fn unit_stride_full_width_ranges() {
    let count:u64=kani::any();
    kani::assume(count>0 && count<=CAP);
    let layout=ArrayLayout::new(0,count,1,0,1).unwrap();
    let a=IndexRange{lo:kani::any(),hi:kani::any()};
    let b=IndexRange{lo:kani::any(),hi:kani::any()};
    let valid=a.lo<a.hi && a.hi<=count && b.lo<b.hi && b.hi<=count;
    let actual=layout.ranges_disjoint(a,b);
    if !valid { assert_eq!(actual,Err(RangeError::InvalidIndexRange)); }
    else {
        let witness=a.lo.max(b.lo);
        let overlaps=witness<a.hi.min(b.hi);
        assert_eq!(actual,Ok(!overlaps));
        if overlaps { assert_eq!(layout.field_bytes(witness),Ok((witness,witness+1))); }
        kani::cover!(overlaps);
        kani::cover!(!overlaps);
    }
}

#[kani::proof]
fn full_width_unit_stride_fields() {
    let base:u64=kani::any();
    let count:u64=kani::any();
    let index:u64=kani::any();
    if let Ok(layout)=ArrayLayout::new(base,count,1,0,1) {
        if index>=count { assert_eq!(layout.field_bytes(index),Err(RangeError::InvalidIndexRange)); }
        else {
            let (lo,hi)=layout.field_bytes(index).unwrap();
            assert_eq!(lo,base+index);
            assert_eq!(hi,lo+1);
            assert!(lo<hi && hi<=CAP);
            kani::cover!(hi==CAP);
        }
    }
}

#[kani::proof]
fn bounded_arbitrary_stride_admission_and_fields() {
    let base:u64=kani::any::<u8>().into();
    let count:u64=kani::any::<u8>().into();
    let stride:u64=kani::any::<u8>().into();
    let off:u64=kani::any::<u8>().into();
    let width:u64=kani::any::<u8>().into();
    let index:u64=kani::any::<u8>().into();
    let expected=count!=0 && stride!=0 && width!=0 && off+width<=stride;
    let actual=ArrayLayout::new(base,count,stride,off,width);
    assert_eq!(actual.is_ok(),expected);
    if let Ok(layout)=actual {
        if index>=count { assert_eq!(layout.field_bytes(index),Err(RangeError::InvalidIndexRange)); }
        else {
            let (lo,hi)=layout.field_bytes(index).unwrap();
            // Widened independent reference evaluated only in bounded domain.
            let oracle=base as u32+index as u32*stride as u32+off as u32;
            assert_eq!(lo,u64::from(oracle));
            assert_eq!(hi,u64::from(oracle+width as u32));
            assert!(lo<hi && hi<=base+count*stride);
        }
    }
    kani::cover!(expected);
    kani::cover!(!expected);
}

#[kani::proof]
fn small_arbitrary_stride_nonoverlap() {
    let count=u64::from(kani::any::<u8>() & 15);
    let stride=u64::from(kani::any::<u8>() & 15);
    let off=u64::from(kani::any::<u8>() & 15);
    let width=u64::from(kani::any::<u8>() & 15);
    let i=u64::from(kani::any::<u8>() & 15);
    let j=u64::from(kani::any::<u8>() & 15);
    if let Ok(layout)=ArrayLayout::new(0,count,stride,off,width) {
        if i<j && j<count {
            let x=layout.field_bytes(i).unwrap();
            let y=layout.field_bytes(j).unwrap();
            assert!(x.1<=y.0);
            kani::cover!(x.1==y.0);
        }
    }
}

#[kani::proof]
fn full_width_boundary_controls() {
    assert_eq!(ArrayLayout::new(0,u64::MAX,2,0,1),Err(RangeError::InvalidLayout));
    assert_eq!(ArrayLayout::new(u64::MAX,1,1,0,1),Err(RangeError::InvalidLayout));
    assert_eq!(ArrayLayout::new(0,1,1,u64::MAX,2),Err(RangeError::InvalidLayout));
    assert_eq!(ArrayLayout::new(CAP,1,1,0,1),Err(RangeError::InvalidLayout));
    let layout=ArrayLayout::new(0,1,CAP,CAP-1,1).unwrap();
    assert_eq!(layout.field_bytes(0),Ok((CAP-1,CAP)));
    assert_eq!(layout.field_bytes(1),Err(RangeError::InvalidIndexRange));
}

// Full-width count=1 eliminates variable multiplication without reducing
// the domains of base, stride, offset, width or index.
#[kani::proof]
fn single_element_arbitrary_stride_full_width() {
    let base:u64=kani::any();
    let stride:u64=kani::any();
    let off:u64=kani::any();
    let width:u64=kani::any();
    let index:u64=kani::any();
    let expected=base<=CAP && stride!=0 && stride<=CAP-base &&
        width!=0 && off<=stride && width<=stride-off;
    let actual=ArrayLayout::new(base,1,stride,off,width);
    assert_eq!(actual.is_ok(),expected);
    if let Ok(layout)=actual {
        if index!=0 { assert_eq!(layout.field_bytes(index),Err(RangeError::InvalidIndexRange)); }
        else {
            let (lo,hi)=layout.field_bytes(index).unwrap();
            assert_eq!(lo,base+off);
            assert_eq!(hi,lo+width);
            assert!(lo<hi && hi<=CAP);
            kani::cover!(hi==CAP);
        }
    }
    kani::cover!(expected);
    kani::cover!(!expected);
}

// Constant strides keep the bit-vector multiplier tractable. The remaining
// five u64 inputs are unrestricted, including field offsets and widths.
fn fixed_stride<const STRIDE:u64>() {
    let base:u64=kani::any();
    let count:u64=kani::any();
    let off:u64=kani::any();
    let width:u64=kani::any();
    let index:u64=kani::any();
    let expected=base<=CAP && count!=0 && count<=(CAP-base)/STRIDE &&
        width!=0 && off<=STRIDE && width<=STRIDE-off;
    let actual=ArrayLayout::new(base,count,STRIDE,off,width);
    assert_eq!(actual.is_ok(),expected);
    if let Ok(layout)=actual {
        if index>=count { assert_eq!(layout.field_bytes(index),Err(RangeError::InvalidIndexRange)); }
        else {
            let (lo,hi)=layout.field_bytes(index).unwrap();
            assert_eq!(u128::from(lo),u128::from(base)+u128::from(index)*u128::from(STRIDE)+u128::from(off));
            assert_eq!(hi,lo+width);
            assert!(lo<hi && hi<=CAP);
        }
    }
    kani::cover!(expected);
    kani::cover!(!expected);
}
#[kani::proof]
fn stride_two_full_width() { fixed_stride::<2>(); }
#[kani::proof]
fn stride_three_full_width() { fixed_stride::<3>(); }
#[kani::proof]
fn stride_eight_full_width() { fixed_stride::<8>(); }
#[kani::proof]
fn stride_page_full_width() { fixed_stride::<4096>(); }
#[kani::proof]
fn stride_address_space_full_width() { fixed_stride::<CAP>(); }
