//! Cross-backend golden for hot-upgrade state memory (v1).
//!
//! `tests/fixtures/actor_heap_upgrade_golden_v1.txt` is a byte copy of the
//! atto-source.llvm fixture. Every case Rust can express is executed and must
//! match it exactly. Every other case must be listed in `STATIC` with the
//! reason Rust rejects it at compile time (see the `compile_fail` doctests in
//! `src/actor_arena/upgrade_v1.rs`); no golden line may go unaccounted for.
use orescranelift::actor_arena::FixedActorArena;
use orescranelift::actor_arena::upgrade_v1::UpgradeStatus;
use std::collections::BTreeMap;

const GOLDEN: &str = include_str!("fixtures/actor_heap_upgrade_golden_v1.txt");

/// Native runtime refusals that are type errors in Rust.
const STATIC: &[(&str, &str)] = &[
    (
        "adopt.in_turn",
        "adopt_v1 needs &mut self; a live ArenaContext holds it",
    ),
    (
        "migrate.in_turn",
        "migrate_v1 consumes self; a live ArenaContext borrows it",
    ),
    (
        "adopt.loan_outstanding",
        "a live &T from get() excludes &mut self",
    ),
    (
        "migrate.loan_outstanding",
        "a live &T from get() excludes the move",
    ),
    (
        "migrate.no_memory.1",
        "migrate allocates nothing: both arenas are inline",
    ),
    (
        "migrate.no_memory.2",
        "migrate allocates nothing: both arenas are inline",
    ),
    (
        "migrate.no_memory.3",
        "migrate allocates nothing: both arenas are inline",
    ),
    (
        "migrate.over_budget",
        "no runtime staging allocation: both arenas are inline, sized at compile time and bounded by MAX_ARENA_INLINE_BYTES",
    ),
    (
        "fence.old_turn_aborts",
        "the old arena and its ArenaContext were consumed by the move",
    ),
    (
        "adopt.retired",
        "a retired (moved) arena cannot be named again",
    ),
    (
        "migrate.retired",
        "a retired (moved) arena cannot be named again",
    ),
];

type V1 = FixedActorArena<i64, 8>;
type V2 = FixedActorArena<i64, 8>;

/// v1 {count, total, limit} -> v2 {count, total, limit*2, version=99}
fn to_v2(
    old: &orescranelift::actor_arena::upgrade_v1::OldFields<'_, i64>,
    new: &mut orescranelift::actor_arena::upgrade_v1::NewFields<'_, i64>,
) -> Result<(), ()> {
    assert_eq!((old.len(), new.len()), (3, 4));
    new.set(0, *old.get(0).unwrap()).unwrap();
    new.set(1, *old.get(1).unwrap()).unwrap();
    new.set(2, old.get(2).unwrap() * 2).unwrap();
    new.set(3, 99).unwrap();
    Ok(())
}

fn status<T>(r: &Result<T, (V1, UpgradeStatus)>) -> u8 {
    match r {
        Ok(_) => 0,
        Err((_, s)) => s.code(),
    }
}

fn v1_with_fields() -> (V1, [orescranelift::actor_arena::ArenaHandle; 3]) {
    let mut a = V1::new(7, 1, 1).unwrap();
    let h = [
        a.try_insert(10).unwrap(),
        a.try_insert(20).unwrap(),
        a.try_insert(30).unwrap(),
    ];
    (a, h)
}

#[test]
fn hot_upgrade_golden_v1_matches_llvm() {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    let mut put = |k: &str, v: String| assert!(out.insert(k.to_string(), v).is_none(), "{k}");

    let mut empty = V1::new(7, 1, 1).unwrap();
    put(
        "adopt.before_first_turn",
        empty.adopt_v1(7, 1, 3, 3).code().to_string(),
    );

    let (mut heap, fields) = v1_with_fields();
    put(
        "adopt.same_shape",
        heap.adopt_v1(7, 1, 3, 3).code().to_string(),
    );
    put(
        "adopt.field_count_mismatch",
        heap.adopt_v1(7, 1, 3, 2).code().to_string(),
    );
    put(
        "adopt.wrong_incarnation",
        heap.adopt_v1(7, 9, 3, 3).code().to_string(),
    );

    let r = heap.migrate_v1::<i64, 8, _>(8, 1, 1, 2, 3, 4, to_v2);
    put("migrate.wrong_actor", status(&r).to_string());
    let heap = r.err().unwrap().0;
    let r = heap.migrate_v1::<i64, 3, _>(7, 1, 1, 2, 3, 4, |_, _| unreachable!());
    put(
        "migrate.fields_exceed_capacity",
        match &r {
            Ok(_) => 0,
            Err((_, s)) => s.code(),
        }
        .to_string(),
    );
    let mut heap = r.err().unwrap().0;

    // A live temporary: adopt keeps it valid, migrate cannot translate it.
    let temp = heap.try_insert(5).unwrap();
    put(
        "adopt.live_temporary",
        heap.adopt_v1(7, 1, 3, 3).code().to_string(),
    );
    let r = heap.migrate_v1::<i64, 8, _>(7, 1, 1, 2, 3, 4, |_, _| unreachable!());
    put("migrate.live_temporary", status(&r).to_string());
    let mut heap = r.err().unwrap().0;
    assert_eq!(heap.take(temp), Ok(5));

    let mut calls = 0;
    let r = heap.migrate_v1::<i64, 8, _>(7, 1, 1, 2, 3, 4, |_, _| {
        calls += 1;
        Err(())
    });
    put("migrate.declined", status(&r).to_string());
    let heap = r.err().unwrap().0;
    assert_eq!(calls, 1);
    put(
        "v1.fields",
        fields
            .iter()
            .map(|h| heap.get(*h).unwrap().to_string())
            .collect::<Vec<_>>()
            .join(" "),
    );

    let r = heap.migrate_v1::<i64, 8, _>(7, 1, 2, 2, 3, 4, to_v2);
    put("migrate.ok", status(&r).to_string());
    let mut v2: V2 = r.ok().unwrap();
    // Fields of the new arena occupy slots 0..4 with generation 1.
    let probe = v2.try_insert(0).unwrap();
    assert_eq!(probe.slot(), 4);
    assert_eq!(v2.take(probe), Ok(0));
    let new_fields: Vec<_> = (0..4).map(|i| field_handle(&mut v2, i)).collect();
    *v2.get_mut(new_fields[3]).unwrap() = 100;
    put(
        "v2.fields",
        new_fields
            .iter()
            .map(|h| v2.get(*h).unwrap().to_string())
            .collect::<Vec<_>>()
            .join(" "),
    );
    put(
        "adopt.v2_same_shape",
        v2.adopt_v1(7, 2, 4, 4).code().to_string(),
    );

    // Fences: identity minted by the old arena never validates.
    put(
        "fence.old_slot_aborts",
        u8::from(v2.get(fields[0]).is_err()).to_string(),
    );
    put(
        "fence.old_incarnation_aborts",
        u8::from(v2.bind_context(7, 1, 2).is_err()).to_string(),
    );

    let fresh = V1::new(7, 1, 3).unwrap();
    let r = fresh.migrate_v1::<i64, 4, _>(7, 1, 2, 4, 3, 4, |_, _| unreachable!());
    put(
        "migrate.before_first_turn",
        match &r {
            Ok(_) => 0,
            Err((_, s)) => s.code(),
        }
        .to_string(),
    );
    let mut fresh_v2 = r.ok().unwrap();
    assert!(fresh_v2.is_empty());
    assert!(fresh_v2.try_insert(1).is_ok());

    // #662 §1: same incarnation across a schema change; the arena ID fences.
    let mut same = FixedActorArena::<i64, 4>::new(7, 5, 10).unwrap();
    let a = same.try_insert(3).unwrap();
    same.try_insert(4).unwrap();
    let r = same.migrate_v1::<i64, 4, _>(7, 5, 5, 11, 2, 3, |old, new| {
        let (x, y) = (*old.get(0).unwrap(), *old.get(1).unwrap());
        new.set(0, x).map_err(drop)?;
        new.set(1, y).map_err(drop)?;
        new.set(2, x + y).map_err(drop)
    });
    put(
        "migrate.same_incarnation",
        match &r {
            Ok(_) => 0,
            Err((_, s)) => s.code(),
        }
        .to_string(),
    );
    let mut same_v2 = r.ok().unwrap();
    let hs: Vec<_> = (0..3).map(|i| field_handle(&mut same_v2, i)).collect();
    put(
        "same_incarnation.fields",
        hs.iter()
            .map(|h| same_v2.get(*h).unwrap().to_string())
            .collect::<Vec<_>>()
            .join(" "),
    );
    put(
        "fence.same_incarnation_old_slot_aborts",
        u8::from(same_v2.get(a).is_err()).to_string(),
    );

    // Every golden line is either executed and equal, or statically excluded.
    let mut executed = 0;
    for line in GOLDEN.lines() {
        let (name, expected) = line.split_once(' ').unwrap();
        match out.remove(name) {
            Some(actual) => {
                assert_eq!(actual, expected, "{name}");
                executed += 1;
            }
            None => assert!(
                STATIC.iter().any(|(n, _)| *n == name),
                "unaccounted golden case {name}"
            ),
        }
    }
    assert!(
        out.is_empty(),
        "cases missing from golden: {:?}",
        out.keys()
    );
    assert_eq!(executed + STATIC.len(), GOLDEN.lines().count());
    println!(
        "ATTO_ACTOR_HEAP_UPGRADE_V1_RS_PASS executed={executed} static={}",
        STATIC.len()
    );
}

/// Handle to field `index`: fields are published with generation 1.
fn field_handle<const M: usize>(
    arena: &mut FixedActorArena<i64, M>,
    index: usize,
) -> orescranelift::actor_arena::ArenaHandle {
    arena.field_handle_v1(index).unwrap()
}

#[test]
fn removed_owned_field_is_dropped_exactly_once() {
    use std::rc::Rc;
    let owner = Rc::new(());
    let mut a = FixedActorArena::<Rc<()>, 2>::new(1, 1, 1).unwrap();
    a.try_insert(Rc::clone(&owner)).unwrap();
    a.try_insert(Rc::clone(&owner)).unwrap();
    assert_eq!(Rc::strong_count(&owner), 3);
    // v2 keeps field 0 only: the removed owner must be released, not leaked.
    let next = a
        .migrate_v1::<Rc<()>, 1, _>(1, 1, 1, 2, 2, 1, |old, new| {
            new.set(0, Rc::clone(old.get(0).unwrap())).map_err(drop)
        })
        .ok()
        .unwrap();
    assert_eq!(Rc::strong_count(&owner), 2);
    drop(next);
    assert_eq!(Rc::strong_count(&owner), 1);
}

#[test]
fn incomplete_migrator_is_declined_and_old_state_returned() {
    let (heap, fields) = v1_with_fields();
    let (heap, s) = heap
        .migrate_v1::<i64, 8, _>(7, 1, 1, 2, 3, 4, |old, new| {
            new.set(0, *old.get(0).unwrap()).map_err(drop)
        })
        .err()
        .unwrap();
    assert_eq!(s, UpgradeStatus::Declined);
    assert_eq!(heap.get(fields[2]), Ok(&30));
    let (heap, s) = heap
        .migrate_v1::<i64, 8, _>(7, 1, 1, 1, 3, 4, to_v2)
        .err()
        .unwrap();
    assert_eq!(
        s,
        UpgradeStatus::Identity,
        "new arena must not reuse the old identity"
    );
    assert_eq!(heap.len(), 3);
}
