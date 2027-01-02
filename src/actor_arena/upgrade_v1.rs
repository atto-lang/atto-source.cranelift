//! Hot upgrade, memory side (v1), for [`FixedActorArena`].
//!
//! Rust port of `atto_actor_heap_adopt_v1` / `atto_actor_heap_migrate_v1`
//! (atto-source.llvm #2146, #2162). Status codes are shared by every backend
//! and checked against `tests/fixtures/actor_heap_upgrade_golden_v1.txt`.
//!
//! Actor state is a field prefix: slots `0..field_count` hold the fields the
//! state descriptor (`state_schema_id`) declares; any other live slot is a
//! temporary. The caller passes field counts from the descriptor.
//!
//! Correct by construction where Rust can say it (spec ch. 27 §3.3, CBC TX
//! rules): both entry points need exclusive access, and `migrate_v1` consumes
//! the old arena by value. So the runtime BUSY and RETIRED refusals of the
//! native heap cannot arise here: a call while a turn's [`super::ArenaContext`]
//! or any borrow of a slot is alive, and any use of the old arena after a
//! successful migration, are compile errors:
//!
//! ```compile_fail
//! use orescranelift::actor_arena::FixedActorArena;
//! let mut arena = FixedActorArena::<i64, 2>::new(7, 1, 1).unwrap();
//! let turn = arena.bind_context(7, 1, 1).unwrap();
//! let _ = arena.migrate_v1::<i64, 2, _>(7, 1, 1, 2, 0, 0, |_, _| Ok(()));
//! drop(turn);
//! ```
//! ```compile_fail
//! use orescranelift::actor_arena::FixedActorArena;
//! let mut arena = FixedActorArena::<i64, 2>::new(7, 1, 1).unwrap();
//! let h = arena.try_insert(1).unwrap();
//! let loan = arena.get(h).unwrap();
//! let _ = arena.adopt_v1(7, 1, 1, 1);
//! let _ = *loan;
//! ```
//! ```compile_fail
//! use orescranelift::actor_arena::FixedActorArena;
//! let arena = FixedActorArena::<i64, 2>::new(7, 1, 1).unwrap();
//! let next = arena.migrate_v1::<i64, 2, _>(7, 1, 1, 2, 0, 0, |_, _| Ok(()));
//! let _ = arena.len();
//! drop(next);
//! ```
//!
//! On any refusal the old arena comes back unchanged. On success it is
//! dropped, so every removed field that owns resources runs its `Drop`.
//! The new arena has a distinct arena ID, so every [`super::ArenaHandle`]
//! minted by the old one is rejected even when the incarnation is kept
//! (a code/schema upgrade keeps it; only restart changes it, #662 §1).
//! Migration allocates nothing: both arenas are inline.

use super::{FixedActorArena, Slot};

/// Stable cross-backend status codes (atto-source.llvm `AttoActorHeapUpgradeStatus`).
#[repr(u8)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpgradeStatus {
    Ok = 0,
    /// Turn, loan or carrier admitted. Statically excluded in Rust.
    Busy = 1,
    /// Heap retired. Statically excluded in Rust (the arena was moved).
    Retired = 2,
    /// Actor id / incarnation mismatch, or the new arena would reuse the old identity.
    Identity = 3,
    /// Field layout mismatch or live non-field temporaries.
    Shape = 4,
    /// The migrator refused, or did not write every new field.
    Declined = 5,
    /// The new arena exceeds the inline storage limits.
    NoMemory = 6,
}

impl UpgradeStatus {
    pub fn code(self) -> u8 {
        self as u8
    }
}

/// Read-only view of the old field prefix handed to a migrator.
pub struct OldFields<'a, T> {
    slots: &'a [Slot<T>],
}

impl<'a, T> OldFields<'a, T> {
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn get(&self, index: usize) -> Option<&'a T> {
        self.slots.get(index).and_then(|slot| slot.value.as_ref())
    }
}

/// Write-once view of the new field prefix, not yet published.
pub struct NewFields<'a, U> {
    slots: &'a mut [Slot<U>],
}

impl<U> NewFields<'_, U> {
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Initialize field `index` once. Out of range or already written returns
    /// the value to the caller rather than dropping or overwriting it.
    pub fn set(&mut self, index: usize, value: U) -> Result<(), U> {
        match self.slots.get_mut(index) {
            Some(slot) if slot.value.is_none() => {
                slot.value = Some(value);
                Ok(())
            }
            _ => Err(value),
        }
    }
}

impl<T, const N: usize> FixedActorArena<T, N> {
    /// `field_count` slots form an initialized prefix and nothing else is
    /// live; an empty arena (first turn not yet run) also qualifies.
    fn fields_only(&self, field_count: usize) -> bool {
        self.live == 0
            || (field_count <= N
                && self.live == field_count
                && self.slots[..field_count].iter().all(|s| s.value.is_some()))
    }

    fn fields_present(&self, field_count: usize) -> bool {
        self.live == 0
            || (field_count <= N && self.slots[..field_count].iter().all(|s| s.value.is_some()))
    }

    /// Handle to live field `index`, for code that addresses actor fields by
    /// descriptor index (as the native `field_read`/`field_write` ABI does).
    pub fn field_handle_v1(&self, index: usize) -> Option<super::ArenaHandle> {
        let slot = self.slots.get(index)?;
        slot.value.as_ref()?;
        Some(super::ArenaHandle {
            actor_id: self.actor_id,
            incarnation: self.incarnation,
            arena_id: self.arena_id,
            slot: index,
            generation: slot.generation,
        })
    }

    /// Same state schema: the new code keeps this arena in place, with no copy.
    /// `old_field_count` comes from the running code's descriptor and
    /// `field_count` from the new one; live temporaries stay valid.
    pub fn adopt_v1(
        &mut self,
        actor_id: u64,
        incarnation: u64,
        old_field_count: usize,
        field_count: usize,
    ) -> UpgradeStatus {
        if actor_id != self.actor_id || incarnation != self.incarnation {
            return UpgradeStatus::Identity;
        }
        if old_field_count != field_count || !self.fields_present(field_count) {
            return UpgradeStatus::Shape;
        }
        UpgradeStatus::Ok
    }

    /// State schema change: build a fresh arena whose first `new_field_count`
    /// slots are written by `migrate` from the old field prefix, then drop the
    /// old arena. Every refusal returns the old arena unchanged. If the old
    /// arena never ran its first turn (empty), `migrate` is not called and
    /// the new code initializes its own fields.
    #[allow(clippy::too_many_arguments)]
    pub fn migrate_v1<U, const M: usize, F>(
        self,
        actor_id: u64,
        incarnation: u64,
        new_incarnation: u64,
        new_arena_id: u64,
        old_field_count: usize,
        new_field_count: usize,
        migrate: F,
    ) -> Result<FixedActorArena<U, M>, (Self, UpgradeStatus)>
    where
        F: FnOnce(&OldFields<'_, T>, &mut NewFields<'_, U>) -> Result<(), ()>,
    {
        if new_incarnation == 0 || new_arena_id == 0 || new_field_count > M {
            return Err((self, UpgradeStatus::Shape));
        }
        if actor_id != self.actor_id
            || incarnation != self.incarnation
            || new_arena_id == self.arena_id
        {
            return Err((self, UpgradeStatus::Identity));
        }
        let mut fresh = match FixedActorArena::<U, M>::new(actor_id, new_incarnation, new_arena_id)
        {
            Ok(fresh) => fresh,
            Err(_) => return Err((self, UpgradeStatus::NoMemory)),
        };
        if !self.fields_only(old_field_count) {
            return Err((self, UpgradeStatus::Shape));
        }
        if self.live != 0 {
            let old = OldFields {
                slots: &self.slots[..old_field_count],
            };
            let mut new = NewFields {
                slots: &mut fresh.slots[..new_field_count],
            };
            if migrate(&old, &mut new).is_err() {
                return Err((self, UpgradeStatus::Declined));
            }
            if fresh.slots[..new_field_count]
                .iter()
                .any(|s| s.value.is_none())
            {
                return Err((self, UpgradeStatus::Declined));
            }
            fresh.live = new_field_count;
        }
        drop(self);
        Ok(fresh)
    }
}
