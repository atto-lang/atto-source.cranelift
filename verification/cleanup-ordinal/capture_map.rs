//! Host scalar ordinal helper only, not guest lowering.
pub fn prefix(count: i32) -> Option<u64> {
    match count {0..=63=>Some((1u64<<count)-1),64=>Some(u64::MAX),_=>None}
}
pub fn valid(capacity:i32,mask:u64)->bool{
    prefix(capacity).is_some_and(|limit|mask&!limit==0 && mask&mask.wrapping_add(1)==0)
}
pub fn next_init(capacity:i32,mask:u64)->Option<u32>{
    let n=mask.count_ones();
    (valid(capacity,mask)&&n<(capacity as u32)).then_some(n)
}
pub fn next_drop(capacity:i32,mask:u64)->Option<u32>{
    if !valid(capacity,mask){return None;}
    mask.count_ones().checked_sub(1)
}
pub fn complete(capacity:i32,mask:u64)->bool{prefix(capacity)==Some(mask)}
