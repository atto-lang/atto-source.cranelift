// This file must not compile: the same affine receipt cannot be reclaimed twice.
#[path = "../../src/physical_reservation_ledger_v1.rs"]
mod ledger;
fn main() {
    let a=ledger::ReservationLedger::<1>::new_dual(4,8);
    let receipt=a.reserve_dual(1,2).unwrap();
    a.acknowledge_reclaim(receipt).unwrap();
    a.acknowledge_reclaim(receipt).unwrap();
}
