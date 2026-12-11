//! Bounded verification of the actual owner storage implementation, not a model copy.
#![allow(dead_code)]
#[path = "../src/layout.rs"]
mod layout;
#[path = "../src/owner_storage_v1.rs"]
mod owner_storage_v1;
use layout::{AddressWidth, LayoutMode, ScalarField};
use owner_storage_v1::{Error, Field, OwnerStorage, Schema, Value};

#[kani::proof]
#[kani::unwind(128)]
fn owner_append_atomicity() {
    let mode = match kani::any::<u8>() % 3 {
        0 => LayoutMode::Aos,
        1 => LayoutMode::Soa,
        _ => LayoutMode::AoSoa { lanes: 2 },
    };
    let width = if kani::any::<bool>() { AddressWidth::Bits32 } else { AddressWidth::Bits64 };
    let mut owner = OwnerStorage::new(
        Schema { nominal: "Pair".into(), exported: false, fields: vec![
            Field { name: "a".into(), kind: ScalarField::I64, mutable: true },
            Field { name: "b".into(), kind: ScalarField::Bool, mutable: false },
        ]}, 2, mode, width).unwrap();
    let a = kani::any::<i64>();
    let b = kani::any::<bool>();
    let c = kani::any::<i64>();
    let d = kani::any::<bool>();
    let row = owner.append(1, 0, &[Value::I64(a), Value::Bool(b)]).unwrap();
    let generation = kani::any::<u64>();
    let index = kani::any::<u64>();
    let valid = kani::any::<bool>();
    let payload = [Value::I64(c), if valid { Value::Bool(d) } else { Value::I64(c) }];
    let result = owner.append(generation, index, &payload);
    if generation == 2 && index == 1 && valid {
        let fresh = result.unwrap();
        assert_eq!((owner.len(), owner.generation()), (2, 3));
        assert_eq!(owner.read_lease(fresh, 0).unwrap().read(), Value::I64(c));
        assert_eq!(owner.read_lease(fresh, 1).unwrap().read(), Value::Bool(d));
        assert!(matches!(owner.read_lease(row, 0), Err(Error::Stale)));
        assert_eq!(owner.append(3, 2, &payload), Err(Error::Capacity));
    } else {
        let expected = if generation != 2 { Error::Stale } else if index != 1 { Error::Bounds } else { Error::Kind };
        assert_eq!(result, Err(expected));
        assert_eq!((owner.len(), owner.generation()), (1, 2));
        assert_eq!(owner.read_lease(row, 0).unwrap().read(), Value::I64(a));
    }
    let previous = owner.row(0, owner.generation()).unwrap();
    assert_eq!(owner.read_lease(previous, 0).unwrap().read(), Value::I64(a));
    assert_eq!(owner.read_lease(previous, 1).unwrap().read(), Value::Bool(b));
    assert!(matches!(owner.write_lease(previous, 1), Err(Error::Immutable)));
    kani::cover!(generation == 2 && index == 1 && valid);
    kani::cover!(generation == 2 && index == 1 && !valid);
}
