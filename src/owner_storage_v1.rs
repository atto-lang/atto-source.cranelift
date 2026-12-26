//! Trusted-host owned physical storage using the existing checked layout planner.
//! No raw guest pointer, JIT lowering, actor scheduling or native ABI claim.
use crate::layout::{AddressWidth, LayoutMode, LayoutPlan, ScalarField, plan_layout};
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

const MAX_BYTES: u64 = 16 * 1024 * 1024;
const MAX_FIELDS: usize = 64;
static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Value {
    I64(i64),
    Bool(bool),
    F64Bits(u64),
}
impl Value {
    fn kind(self) -> ScalarField {
        match self {
            Self::I64(_) => ScalarField::I64,
            Self::Bool(_) => ScalarField::Bool,
            Self::F64Bits(_) => ScalarField::F64,
        }
    }
    fn bits(self) -> [u8; 8] {
        match self {
            Self::I64(v) => v.to_le_bytes(),
            Self::F64Bits(v) => v.to_le_bytes(),
            Self::Bool(v) => u64::from(v).to_le_bytes(),
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Field {
    pub name: String,
    pub kind: ScalarField,
    pub mutable: bool,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Schema {
    pub nominal: String,
    pub exported: bool,
    pub fields: Vec<Field>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Schema,
    Capacity,
    Stale,
    Foreign,
    Bounds,
    Immutable,
    Kind,
    Exhausted,
    Geometry,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Row {
    owner: u64,
    generation: u64,
    index: u64,
}
// Pure production admission shared by the actual append path and bounded proofs.
fn append_admission(
    current: u64,
    length: u64,
    capacity: u64,
    fields: usize,
    generation: u64,
    row: u64,
    values: usize,
) -> Result<u64, Error> {
    if generation != current {
        return Err(Error::Stale);
    }
    if row != length {
        return Err(Error::Bounds);
    }
    if length >= capacity {
        return Err(Error::Capacity);
    }
    if values != fields {
        return Err(Error::Schema);
    }
    current.checked_add(1).ok_or(Error::Exhausted)
}

fn row_admission(identity: u64, generation: u64, length: u64, row: Row) -> Result<(), Error> {
    if row.owner != identity {
        return Err(Error::Foreign);
    }
    if row.generation != generation {
        return Err(Error::Stale);
    }
    if row.index >= length {
        return Err(Error::Bounds);
    }
    Ok(())
}

pub struct OwnerStorage {
    schema: Schema,
    layout: LayoutPlan,
    bytes: Box<[u8]>,
    identity: u64,
    generation: u64,
    length: u64,
}
impl OwnerStorage {
    pub fn new(
        schema: Schema,
        capacity: u64,
        mode: LayoutMode,
        width: AddressWidth,
    ) -> Result<Self, Error> {
        let valid = |s: &str| !s.is_empty() && s.len() < 64 && !s.contains('\0');
        if !valid(&schema.nominal)
            || schema.fields.is_empty()
            || schema.fields.len() > MAX_FIELDS
            || schema.fields.iter().enumerate().any(|(i, f)| {
                !valid(&f.name)
                    || !matches!(
                        f.kind,
                        ScalarField::I64 | ScalarField::Bool | ScalarField::F64
                    )
                    || schema.fields[..i].iter().any(|p| p.name == f.name)
            })
        {
            return Err(Error::Schema);
        }
        if capacity == 0 {
            return Err(Error::Capacity);
        }
        let kinds: Vec<_> = schema.fields.iter().map(|f| f.kind).collect();
        let layout =
            plan_layout(&kinds, capacity, mode, width, MAX_BYTES).map_err(|_| Error::Geometry)?;
        let extent = usize::try_from(layout.allocation_bytes()).map_err(|_| Error::Geometry)?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(extent)
            .map_err(|_| Error::Capacity)?;
        bytes.resize(extent, 0);
        let mut identity = NEXT_OWNER.load(Ordering::Relaxed);
        loop {
            let next = identity.checked_add(1).ok_or(Error::Exhausted)?;
            match NEXT_OWNER.compare_exchange_weak(
                identity,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(actual) => identity = actual,
            }
        }
        Ok(Self {
            schema,
            layout,
            bytes: bytes.into_boxed_slice(),
            identity,
            generation: 1,
            length: 0,
        })
    }
    /// Trusted host scope: the cancellation handle can be signalled by a
    /// different thread, but owner access and leases remain thread-bound.
    /// A fresh scope receives a distinct, non-resettable cancellation flag.
    pub fn open_scope(&mut self) -> (OwnerScope<'_>, CancellationHandle) {
        let state = Arc::new(ScopeSignal::new(None, 1));
        (
            OwnerScope {
                owner: self,
                state: Arc::clone(&state),
                thread_bound: PhantomData,
            },
            CancellationHandle { state },
        )
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn len(&self) -> u64 {
        self.length
    }
    pub fn capacity(&self) -> u64 {
        self.layout.capacity()
    }
    pub fn is_empty(&self) -> bool {
        self.length == 0
    }
    pub fn validate_empty(
        &self,
        schema: &Schema,
        capacity: u64,
        generation: u64,
    ) -> Result<(), Error> {
        if generation != self.generation {
            return Err(Error::Stale);
        }
        if schema != &self.schema || capacity != self.layout.capacity() || !self.is_empty() {
            return Err(Error::Schema);
        }
        Ok(())
    }
    fn range(&self, row: u64, field: usize) -> Result<(usize, usize), Error> {
        let f = self.schema.fields.get(field).ok_or(Error::Bounds)?;
        let start = usize::try_from(
            self.layout
                .field_offset(field, row)
                .map_err(|_| Error::Bounds)?,
        )
        .map_err(|_| Error::Geometry)?;
        let width = f.kind.bytes() as usize;
        let end = start.checked_add(width).ok_or(Error::Geometry)?;
        if end > self.bytes.len() {
            return Err(Error::Geometry);
        }
        Ok((start, end))
    }
    pub fn append(
        &mut self,
        generation: u64,
        expected_row: u64,
        values: &[Value],
    ) -> Result<Row, Error> {
        let next = append_admission(
            self.generation,
            self.length,
            self.layout.capacity(),
            self.schema.fields.len(),
            generation,
            expected_row,
            values.len(),
        )?;
        // Preflight every payload and cell before the first byte write. Fixed
        // scratch space; no dynamic allocation or fallible operation after preflight.
        let mut ranges = [(0usize, 0usize); MAX_FIELDS];
        for (i, value) in values.iter().enumerate() {
            if value.kind() != self.schema.fields[i].kind {
                return Err(Error::Kind);
            }
            ranges[i] = self.range(expected_row, i)?;
        }
        for (i, value) in values.iter().enumerate() {
            let (start, end) = ranges[i];
            self.bytes[start..end].copy_from_slice(&value.bits()[..end - start]);
        }
        self.length += 1;
        self.generation = next;
        Ok(Row {
            owner: self.identity,
            generation: next,
            index: expected_row,
        })
    }
    /// Zero initialization uses the same transactional append path as an
    /// explicit payload. The fixed stack scratch introduces no allocation.
    /// Exclusive ownership excludes all live leases during publication.
    pub fn append_zeroed_row(&mut self, generation: u64, expected_row: u64) -> Result<Row, Error> {
        let mut values = [Value::I64(0); MAX_FIELDS];
        for (dst, field) in values.iter_mut().zip(&self.schema.fields) {
            *dst = match field.kind {
                ScalarField::I64 => Value::I64(0),
                ScalarField::Bool => Value::Bool(false),
                ScalarField::F64 => Value::F64Bits(0),
                _ => return Err(Error::Schema),
            };
        }
        let count = self.schema.fields.len();
        self.append(generation, expected_row, &values[..count])
    }
    pub fn row(&self, index: u64, generation: u64) -> Result<Row, Error> {
        if generation != self.generation {
            return Err(Error::Stale);
        }
        if index >= self.length {
            return Err(Error::Bounds);
        }
        Ok(Row {
            owner: self.identity,
            generation,
            index,
        })
    }
    fn validate_row(&self, row: Row, field: usize) -> Result<(usize, usize), Error> {
        row_admission(self.identity, self.generation, self.length, row)?;
        self.range(row.index, field)
    }
    /// The shared borrow pins the entire owner. No raw storage escapes.
    pub fn read_lease(&self, row: Row, field: usize) -> Result<ReadLease<'_>, Error> {
        let (start, end) = self.validate_row(row, field)?;
        Ok(ReadLease {
            bytes: &self.bytes[start..end],
            kind: self.schema.fields[field].kind,
            thread_bound: PhantomData,
        })
    }
    /// Exclusive borrow forbids structural mutation, other leases and owner
    /// destruction until release/drop, including on normal Rust unwinding.
    pub fn write_lease(&mut self, row: Row, field: usize) -> Result<WriteLease<'_>, Error> {
        let (start, end) = self.validate_row(row, field)?;
        if !self.schema.fields[field].mutable {
            return Err(Error::Immutable);
        }
        let kind = self.schema.fields[field].kind;
        Ok(WriteLease {
            bytes: &mut self.bytes[start..end],
            kind,
            thread_bound: PhantomData,
        })
    }
}
const SIGNAL_ACTIVE: u8 = 0;
const SIGNAL_CANCELLED: u8 = 1;
const SIGNAL_EXITED: u8 = 2;
const MAX_SCOPE_DEPTH: u8 = 64;

struct ScopeSignal {
    phase: AtomicU8,
    parent: Option<Arc<ScopeSignal>>,
    depth: u8,
}
impl ScopeSignal {
    fn new(parent: Option<Arc<ScopeSignal>>, depth: u8) -> Self {
        Self {
            phase: AtomicU8::new(SIGNAL_ACTIVE),
            parent,
            depth,
        }
    }
    fn admits(&self) -> bool {
        // Immutable ancestry and monotonic phases: a successful scan
        // linearizes at the first load. No allocation on this path.
        let mut cursor = Some(self);
        while let Some(state) = cursor {
            if state.phase.load(Ordering::SeqCst) != SIGNAL_ACTIVE {
                return false;
            }
            cursor = state.parent.as_deref();
        }
        true
    }
}
/// A signal-only capability. No owner bytes, lease or reset API.
#[derive(Clone)]
pub struct CancellationHandle {
    state: Arc<ScopeSignal>,
}
impl CancellationHandle {
    /// Returns true only for the exact active-to-cancelled transition.
    pub fn cancel(&self) -> bool {
        self.state
            .phase
            .compare_exchange(
                SIGNAL_ACTIVE,
                SIGNAL_CANCELLED,
                Ordering::SeqCst,
                Ordering::SeqCst,
            )
            .is_ok()
    }
    /// Admission is sealed by own or ancestor cancellation or exit.
    pub fn is_cancelled(&self) -> bool {
        !self.state.admits()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScopeError {
    Cancelled,
    DepthLimit,
    Storage(Error),
}
impl From<Error> for ScopeError {
    fn from(error: Error) -> Self {
        Self::Storage(error)
    }
}

/// Host-only cooperative scope. An admission that observes an uncancelled
/// flag linearizes before a concurrent cancellation. Subsequent admissions
/// are denied. Existing leases remain valid and borrow the scope, so neither
/// scope nor owner can be destroyed while they are still used.
pub struct OwnerScope<'a> {
    owner: &'a mut OwnerStorage,
    state: Arc<ScopeSignal>,
    thread_bound: PhantomData<Rc<()>>,
}
impl OwnerScope<'_> {
    fn admit(&self) -> Result<(), ScopeError> {
        if self.state.admits() {
            Ok(())
        } else {
            Err(ScopeError::Cancelled)
        }
    }
    /// A child exclusively reborrows the owner. The parent cannot finish
    /// or access storage while the child remains borrowed. The depth cap is
    /// a host candidate policy, not a language-wide limit.
    pub fn open_child(&mut self) -> Result<(OwnerScope<'_>, CancellationHandle), ScopeError> {
        self.admit()?;
        if self.state.depth >= MAX_SCOPE_DEPTH {
            return Err(ScopeError::DepthLimit);
        }
        let state = Arc::new(ScopeSignal::new(
            Some(Arc::clone(&self.state)),
            self.state.depth + 1,
        ));
        Ok((
            OwnerScope {
                owner: &mut *self.owner,
                state: Arc::clone(&state),
                thread_bound: PhantomData,
            },
            CancellationHandle { state },
        ))
    }
    pub fn row(&self, index: u64, generation: u64) -> Result<Row, ScopeError> {
        self.admit()?;
        Ok(self.owner.row(index, generation)?)
    }
    pub fn append(
        &mut self,
        generation: u64,
        expected_row: u64,
        values: &[Value],
    ) -> Result<Row, ScopeError> {
        self.admit()?;
        Ok(self.owner.append(generation, expected_row, values)?)
    }
    pub fn append_zeroed_row(
        &mut self,
        generation: u64,
        expected_row: u64,
    ) -> Result<Row, ScopeError> {
        self.admit()?;
        Ok(self.owner.append_zeroed_row(generation, expected_row)?)
    }
    pub fn read_lease(&self, row: Row, field: usize) -> Result<ReadLease<'_>, ScopeError> {
        self.admit()?;
        Ok(self.owner.read_lease(row, field)?)
    }
    pub fn write_lease(&mut self, row: Row, field: usize) -> Result<WriteLease<'_>, ScopeError> {
        self.admit()?;
        Ok(self.owner.write_lease(row, field)?)
    }
    pub fn finish(self) {}
}
impl Drop for OwnerScope<'_> {
    fn drop(&mut self) {
        self.state.phase.store(SIGNAL_EXITED, Ordering::SeqCst);
    }
}

fn decode(bytes: &[u8], kind: ScalarField) -> Value {
    match kind {
        ScalarField::Bool => Value::Bool(bytes[0] != 0),
        ScalarField::I64 => Value::I64(i64::from_le_bytes(
            bytes.try_into().expect("validated cell"),
        )),
        ScalarField::F64 => Value::F64Bits(u64::from_le_bytes(
            bytes.try_into().expect("validated cell"),
        )),
        _ => unreachable!("validated scalar kind"),
    }
}
pub struct ReadLease<'a> {
    bytes: &'a [u8],
    kind: ScalarField,
    thread_bound: PhantomData<Rc<()>>,
}
impl ReadLease<'_> {
    pub fn read(&self) -> Value {
        decode(self.bytes, self.kind)
    }
}
pub struct WriteLease<'a> {
    bytes: &'a mut [u8],
    kind: ScalarField,
    thread_bound: PhantomData<Rc<()>>,
}
impl WriteLease<'_> {
    pub fn read(&self) -> Value {
        decode(self.bytes, self.kind)
    }
    // Test-only invocation boundary; never expose a raw cell to safe callers.
    // SAFETY: entry must be the fixed matching kernel, with no retained pointer
    // or extra accesses; its executable mapping must remain live for the call.
    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) unsafe fn invoke_test_kernel(
        &mut self,
        entry: unsafe extern "C" fn(*mut u8, u64) -> u64,
        value: Value,
    ) -> Result<Value, Error> {
        if value.kind() != self.kind {
            return Err(Error::Kind);
        }
        let bits = u64::from_le_bytes(value.bits());
        let result = unsafe { entry(self.bytes.as_mut_ptr(), bits) };
        if result != bits {
            return Err(Error::Kind);
        }
        Ok(decode(self.bytes, self.kind))
    }
    pub fn write(&mut self, value: Value) -> Result<(), Error> {
        if value.kind() != self.kind {
            return Err(Error::Kind);
        }
        self.bytes
            .copy_from_slice(&value.bits()[..self.bytes.len()]);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn schema() -> Schema {
        Schema {
            nominal: "Particle".into(),
            exported: false,
            fields: vec![
                Field {
                    name: "id".into(),
                    kind: ScalarField::I64,
                    mutable: true,
                },
                Field {
                    name: "enabled".into(),
                    kind: ScalarField::Bool,
                    mutable: false,
                },
                Field {
                    name: "weight".into(),
                    kind: ScalarField::F64,
                    mutable: true,
                },
            ],
        }
    }
    #[test]
    fn mixed_scalars_transactional_across_layouts() {
        for mode in [
            LayoutMode::Aos,
            LayoutMode::Soa,
            LayoutMode::AoSoa { lanes: 4 },
        ] {
            for width in [AddressWidth::Bits32, AddressWidth::Bits64] {
                let mut owner = OwnerStorage::new(schema(), 5, mode, width).unwrap();
                assert_eq!(owner.validate_empty(&schema(), 5, 1), Ok(()));
                let before = owner.bytes.clone();
                assert_eq!(
                    owner.append(1, 0, &[Value::I64(11), Value::Bool(true), Value::I64(12)]),
                    Err(Error::Kind)
                );
                assert_eq!(owner.bytes, before);
                assert_eq!((owner.len(), owner.generation()), (0, 1));
                let nan = Value::F64Bits(0x7ff8_0000_0000_0042);
                let row = owner
                    .append(1, 0, &[Value::I64(11), Value::Bool(true), nan])
                    .unwrap();
                assert!(matches!(owner.write_lease(row, 1), Err(Error::Immutable)));
                assert_eq!(owner.read_lease(row, 2).unwrap().read(), nan);
                let mut lease = owner.write_lease(row, 0).unwrap();
                assert_eq!(lease.write(Value::Bool(false)), Err(Error::Kind));
                assert_eq!(lease.read(), Value::I64(11));
                lease.write(Value::I64(42)).unwrap();
                assert_eq!(owner.read_lease(row, 0).unwrap().read(), Value::I64(42));
                let other = owner
                    .append(
                        2,
                        1,
                        &[Value::I64(-1), Value::Bool(false), Value::F64Bits(1 << 63)],
                    )
                    .unwrap();
                assert!(matches!(owner.read_lease(row, 0), Err(Error::Stale)));
                assert_eq!(
                    owner.read_lease(other, 2).unwrap().read(),
                    Value::F64Bits(1 << 63)
                );
            }
        }
    }
    #[test]
    fn nominal_capacity_generation_and_foreign_authority() {
        let mut a = OwnerStorage::new(schema(), 1, LayoutMode::Soa, AddressWidth::Bits32).unwrap();
        let mut b = OwnerStorage::new(schema(), 1, LayoutMode::Soa, AddressWidth::Bits32).unwrap();
        let mut wrong = schema();
        wrong.nominal = "Other".into();
        assert_eq!(a.validate_empty(&wrong, 1, 1), Err(Error::Schema));
        assert_eq!(a.validate_empty(&schema(), 2, 1), Err(Error::Schema));
        let values = [Value::I64(1), Value::Bool(false), Value::F64Bits(2)];
        let ra = a.append(1, 0, &values).unwrap();
        b.append(1, 0, &values).unwrap();
        assert!(matches!(b.read_lease(ra, 0), Err(Error::Foreign)));
        assert_eq!(a.append(1, 1, &values), Err(Error::Stale));
        assert_eq!(a.append(2, 1, &values), Err(Error::Capacity));
        let x = a.read_lease(ra, 0).unwrap();
        let y = a.read_lease(ra, 1).unwrap();
        assert_eq!((x.read(), y.read()), (Value::I64(1), Value::Bool(false)));
    }
    #[test]
    fn zeroed_append_and_initialized_prefix_stress() {
        const CAP: u64 = 8193;
        for mode in [
            LayoutMode::Aos,
            LayoutMode::Soa,
            LayoutMode::AoSoa { lanes: 4 },
        ] {
            for width in [AddressWidth::Bits32, AddressWidth::Bits64] {
                let mut owner = OwnerStorage::new(schema(), CAP, mode, width).unwrap();
                assert_eq!(owner.capacity(), CAP);
                assert!(matches!(owner.row(0, 1), Err(Error::Bounds)));
                let before = owner.bytes.clone();
                assert_eq!(owner.append_zeroed_row(0, 0), Err(Error::Stale));
                assert_eq!(owner.append_zeroed_row(1, 1), Err(Error::Bounds));
                assert_eq!(owner.bytes, before);
                let mut previous = None;
                for i in 0..CAP {
                    let row = owner.append_zeroed_row(i + 1, i).unwrap();
                    if let Some(old) = previous {
                        assert!(matches!(owner.read_lease(old, 0), Err(Error::Stale)));
                    }
                    previous = Some(row);
                    assert_eq!(owner.len(), i + 1);
                    assert_eq!(owner.generation(), i + 2);
                    assert_eq!(owner.read_lease(row, 0).unwrap().read(), Value::I64(0));
                    assert_eq!(owner.read_lease(row, 1).unwrap().read(), Value::Bool(false));
                    assert_eq!(owner.read_lease(row, 2).unwrap().read(), Value::F64Bits(0));
                    assert!(matches!(owner.write_lease(row, 1), Err(Error::Immutable)));
                    owner
                        .write_lease(row, 0)
                        .unwrap()
                        .write(Value::I64(i as i64))
                        .unwrap();
                    owner
                        .write_lease(row, 2)
                        .unwrap()
                        .write(Value::F64Bits(i | (1 << 63)))
                        .unwrap();
                    assert!(matches!(owner.row(i + 1, i + 2), Err(Error::Bounds)));
                }
                for i in 0..16384 {
                    let index = i % CAP;
                    let row = owner.row(index, CAP + 1).unwrap();
                    assert_eq!(
                        owner.read_lease(row, 0).unwrap().read(),
                        Value::I64(index as i64)
                    );
                    assert_eq!(
                        owner.read_lease(row, 2).unwrap().read(),
                        Value::F64Bits(index | (1 << 63))
                    );
                }
                let prior = owner.bytes.clone();
                assert_eq!(owner.append_zeroed_row(CAP + 1, CAP), Err(Error::Capacity));
                assert_eq!((owner.len(), owner.generation()), (CAP, CAP + 1));
                assert_eq!(owner.bytes, prior);
                owner.generation = u64::MAX;
                assert_eq!(owner.append_zeroed_row(u64::MAX, CAP), Err(Error::Capacity));
                let mut exhausted = OwnerStorage::new(schema(), 1, mode, width).unwrap();
                exhausted.generation = u64::MAX;
                assert_eq!(
                    exhausted.append_zeroed_row(u64::MAX, 0),
                    Err(Error::Exhausted)
                );
                assert_eq!(exhausted.len(), 0);
                assert!(exhausted.bytes.iter().all(|&b| b == 0));
            }
        }
    }
    #[test]
    fn cancellation_preserves_borrowed_pins_and_fences_new_admission() {
        for mode in [
            LayoutMode::Aos,
            LayoutMode::Soa,
            LayoutMode::AoSoa { lanes: 4 },
        ] {
            for width in [AddressWidth::Bits32, AddressWidth::Bits64] {
                for i in 0..32 {
                    let mut owner = OwnerStorage::new(schema(), 2, mode, width).unwrap();
                    let values = [Value::I64(i), Value::Bool(true), Value::F64Bits(3)];
                    let (mut scope, cancel) = owner.open_scope();
                    let row = scope.append(1, 0, &values).unwrap();
                    assert_eq!(scope.row(0, 2), Ok(row));
                    assert!(matches!(
                        scope.row(0, 1),
                        Err(ScopeError::Storage(Error::Stale))
                    ));
                    {
                        let mut write = scope.write_lease(row, 0).unwrap();
                        let signal = cancel.clone();
                        std::thread::scope(|threads| {
                            let task = threads.spawn(move || signal.cancel());
                            assert!(task.join().unwrap());
                        });
                        assert_eq!(write.read(), Value::I64(i));
                        write.write(Value::I64(i + 1)).unwrap();
                        assert_eq!(write.read(), Value::I64(i + 1));
                    }
                    assert!(cancel.is_cancelled());
                    assert!(!cancel.cancel());
                    assert!(matches!(
                        scope.read_lease(row, 0),
                        Err(ScopeError::Cancelled)
                    ));
                    assert!(matches!(
                        scope.write_lease(row, 0),
                        Err(ScopeError::Cancelled)
                    ));
                    assert_eq!(scope.row(0, 2), Err(ScopeError::Cancelled));
                    assert_eq!(scope.append(2, 1, &values), Err(ScopeError::Cancelled));
                    assert_eq!(scope.append_zeroed_row(2, 1), Err(ScopeError::Cancelled));
                    scope.finish();
                    assert_eq!((owner.len(), owner.generation()), (1, 2));
                    let (mut replacement, next) = owner.open_scope();
                    assert!(!next.is_cancelled());
                    assert!(!cancel.cancel());
                    let read = replacement.read_lease(row, 0).unwrap();
                    assert_eq!(read.read(), Value::I64(i + 1));
                    assert_eq!(
                        replacement.read_lease(row, 1).unwrap().read(),
                        Value::Bool(true)
                    );
                    let row2 = replacement.append_zeroed_row(2, 1).unwrap();
                    assert_eq!(
                        replacement.read_lease(row2, 0).unwrap().read(),
                        Value::I64(0)
                    );
                    replacement.finish();
                }
            }
        }
    }

    #[test]
    fn inherited_scope_cancellation_preserves_existing_child_lease() {
        for mode in [
            LayoutMode::Aos,
            LayoutMode::Soa,
            LayoutMode::AoSoa { lanes: 4 },
        ] {
            for width in [AddressWidth::Bits32, AddressWidth::Bits64] {
                for _ in 0..32 {
                    let mut owner = OwnerStorage::new(schema(), 2, mode, width).unwrap();
                    let (mut parent, signal) = owner.open_scope();
                    let row = parent
                        .append(
                            1,
                            0,
                            &[Value::I64(17), Value::Bool(true), Value::F64Bits(3)],
                        )
                        .unwrap();
                    let (mut child, child_signal) = parent.open_child().unwrap();
                    let (mut grandchild, grandchild_signal) = child.open_child().unwrap();
                    {
                        let mut lease = grandchild.write_lease(row, 0).unwrap();
                        let cross = signal.clone();
                        assert!(std::thread::spawn(move || cross.cancel()).join().unwrap());
                        assert!(grandchild_signal.is_cancelled());
                        assert_eq!(lease.read(), Value::I64(17));
                        lease.write(Value::I64(29)).unwrap();
                    }
                    assert!(matches!(
                        grandchild.read_lease(row, 0),
                        Err(ScopeError::Cancelled)
                    ));
                    assert!(matches!(
                        grandchild.open_child(),
                        Err(ScopeError::Cancelled)
                    ));
                    grandchild.finish();
                    assert!(!grandchild_signal.cancel());
                    assert!(child_signal.is_cancelled());
                    assert!(matches!(
                        child.append_zeroed_row(2, 1),
                        Err(ScopeError::Cancelled)
                    ));
                    child.finish();
                    assert!(!child_signal.cancel());
                    assert!(matches!(parent.open_child(), Err(ScopeError::Cancelled)));
                    parent.finish();
                    let (replacement, fresh) = owner.open_scope();
                    assert!(!signal.cancel() && !fresh.is_cancelled());
                    assert_eq!(
                        replacement.read_lease(row, 0).unwrap().read(),
                        Value::I64(29)
                    );
                    replacement.finish();
                    assert!(!fresh.cancel()); // uncancelled exit is terminal too
                }
            }
        }
    }
    #[test]
    fn scope_depth_and_unwind_exit_are_terminal() {
        fn descend(scope: &mut OwnerScope<'_>, depth: u8) {
            if depth == MAX_SCOPE_DEPTH {
                assert!(matches!(scope.open_child(), Err(ScopeError::DepthLimit)));
                return;
            }
            let (mut child, handle) = scope.open_child().unwrap();
            descend(&mut child, depth + 1);
            child.finish();
            assert!(!handle.cancel());
        }
        let mut owner =
            OwnerStorage::new(schema(), 2, LayoutMode::Aos, AddressWidth::Bits64).unwrap();
        let (mut root, handle) = owner.open_scope();
        descend(&mut root, 1);
        let mut escaped = None;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let (_child, signal) = root.open_child().unwrap();
            escaped = Some(signal);
            panic!("scope unwind control");
        }));
        assert!(result.is_err());
        assert!(!escaped.unwrap().cancel());
        assert!(!handle.is_cancelled());
        root.finish();
        assert!(!handle.cancel());
    }
    #[test]
    fn generation_exhaustion_and_unwind_cleanup() {
        let mut owner =
            OwnerStorage::new(schema(), 2, LayoutMode::Aos, AddressWidth::Bits64).unwrap();
        let values = [Value::I64(1), Value::Bool(true), Value::F64Bits(3)];
        let row = owner.append(1, 0, &values).unwrap();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut l = owner.write_lease(row, 0).unwrap();
            l.write(Value::I64(42)).unwrap();
            panic!("test unwind");
        }));
        assert!(result.is_err());
        assert_eq!(owner.read_lease(row, 0).unwrap().read(), Value::I64(42));
        owner.generation = u64::MAX;
        let prior = owner.bytes.clone();
        assert_eq!(owner.append(u64::MAX, 1, &values), Err(Error::Exhausted));
        assert_eq!(owner.bytes, prior);
        assert_eq!(owner.len(), 1);
    }
}

// Bounded model checking of the actual write lease methods. No copy of
// production operations and no allocator or scheduler stub.
#[cfg(kani)]
mod kani_write_lease {
    use super::*;

    #[kani::proof]
    #[kani::unwind(12)]
    fn actual_write_lease_i64() {
        let prior = kani::any::<i64>();
        let next = kani::any::<i64>();
        let mut bytes = prior.to_le_bytes();
        let mut lease = WriteLease {
            bytes: &mut bytes,
            kind: ScalarField::I64,
            thread_bound: PhantomData,
        };
        assert_eq!(lease.read(), Value::I64(prior));
        assert_eq!(lease.write(Value::Bool(kani::any())), Err(Error::Kind));
        assert_eq!(lease.read(), Value::I64(prior));
        assert_eq!(lease.write(Value::F64Bits(kani::any())), Err(Error::Kind));
        assert_eq!(lease.read(), Value::I64(prior));
        assert_eq!(lease.write(Value::I64(next)), Ok(()));
        assert_eq!(lease.read(), Value::I64(next));
        assert_eq!(bytes, next.to_le_bytes());
    }

    #[kani::proof]
    #[kani::unwind(12)]
    fn actual_write_lease_bool() {
        let prior = kani::any::<bool>();
        let next = kani::any::<bool>();
        let mut bytes = [u8::from(prior)];
        let mut lease = WriteLease {
            bytes: &mut bytes,
            kind: ScalarField::Bool,
            thread_bound: PhantomData,
        };
        assert_eq!(lease.read(), Value::Bool(prior));
        assert_eq!(lease.write(Value::I64(kani::any())), Err(Error::Kind));
        assert_eq!(lease.read(), Value::Bool(prior));
        assert_eq!(lease.write(Value::F64Bits(kani::any())), Err(Error::Kind));
        assert_eq!(lease.read(), Value::Bool(prior));
        assert_eq!(lease.write(Value::Bool(next)), Ok(()));
        assert_eq!(lease.read(), Value::Bool(next));
        assert_eq!(bytes, [u8::from(next)]);
    }

    #[kani::proof]
    #[kani::unwind(12)]
    fn actual_write_lease_f64_bits() {
        let prior = kani::any::<u64>();
        let next = kani::any::<u64>();
        let mut bytes = prior.to_le_bytes();
        let mut lease = WriteLease {
            bytes: &mut bytes,
            kind: ScalarField::F64,
            thread_bound: PhantomData,
        };
        assert_eq!(lease.read(), Value::F64Bits(prior));
        assert_eq!(lease.write(Value::I64(kani::any())), Err(Error::Kind));
        assert_eq!(lease.read(), Value::F64Bits(prior));
        assert_eq!(lease.write(Value::Bool(kani::any())), Err(Error::Kind));
        assert_eq!(lease.read(), Value::F64Bits(prior));
        assert_eq!(lease.write(Value::F64Bits(next)), Ok(()));
        assert_eq!(lease.read(), Value::F64Bits(next));
        assert_eq!(bytes, next.to_le_bytes());
    }
}

#[cfg(kani)]
mod kani_owner_admission {
    use super::*;

    #[kani::proof]
    fn actual_append_admission_full_width() {
        let current: u64 = kani::any();
        let length: u64 = kani::any();
        let capacity: u64 = kani::any();
        let fields: usize = kani::any();
        let generation: u64 = kani::any();
        let row: u64 = kani::any();
        let values: usize = kani::any();
        let result = append_admission(current, length, capacity, fields, generation, row, values);
        match result {
            Ok(next) => {
                assert_eq!(generation, current);
                assert_eq!(row, length);
                assert!(length < capacity);
                assert_eq!(values, fields);
                assert!(next > current);
                assert_eq!(next - current, 1);
                assert!(length.checked_add(1).is_some());
            }
            Err(Error::Stale) => assert_ne!(generation, current),
            Err(Error::Bounds) => assert!(generation == current && row != length),
            Err(Error::Capacity) => {
                assert!(generation == current && row == length && length >= capacity)
            }
            Err(Error::Schema) => assert!(
                generation == current && row == length && length < capacity && values != fields
            ),
            Err(Error::Exhausted) => assert!(
                generation == current
                    && row == length
                    && length < capacity
                    && values == fields
                    && current == u64::MAX
            ),
            _ => panic!("unexpected admission result"),
        }
        if generation == current
            && row == length
            && length < capacity
            && values == fields
            && current < u64::MAX
        {
            assert_eq!(result, Ok(current + 1));
        }
        kani::cover!(result.is_ok());
        kani::cover!(result == Err(Error::Exhausted));
    }

    #[kani::proof]
    fn actual_row_admission_full_width() {
        let identity: u64 = kani::any();
        let generation: u64 = kani::any();
        let length: u64 = kani::any();
        let row = Row {
            owner: kani::any(),
            generation: kani::any(),
            index: kani::any(),
        };
        let result = row_admission(identity, generation, length, row);
        match result {
            Ok(()) => {
                assert!(row.owner == identity && row.generation == generation && row.index < length)
            }
            Err(Error::Foreign) => assert_ne!(row.owner, identity),
            Err(Error::Stale) => assert!(row.owner == identity && row.generation != generation),
            Err(Error::Bounds) => assert!(
                row.owner == identity && row.generation == generation && row.index >= length
            ),
            _ => panic!("unexpected row admission result"),
        }
        if row.owner == identity && row.generation == generation && row.index < length {
            assert_eq!(result, Ok(()));
        }
        kani::cover!(result.is_ok());
    }
}

#[cfg(kani)]
mod kani_append_bytes {
    use super::*;

    // A concrete valid allocation bypasses allocator and identity issuance,
    // but append itself is the production method, not a reimplementation.
    fn fixture() -> OwnerStorage {
        let schema = Schema {
            nominal: "Pair".into(),
            exported: false,
            fields: vec![
                Field {
                    name: "a".into(),
                    kind: ScalarField::I64,
                    mutable: true,
                },
                Field {
                    name: "b".into(),
                    kind: ScalarField::Bool,
                    mutable: false,
                },
            ],
        };
        let layout = plan_layout(
            &[ScalarField::I64, ScalarField::Bool],
            2,
            LayoutMode::Aos,
            AddressWidth::Bits64,
            32,
        )
        .unwrap();
        let mut bytes = Box::new([0xa5; 32]);
        bytes[0..8].copy_from_slice(&17i64.to_le_bytes());
        bytes[8] = 1;
        OwnerStorage {
            schema,
            layout,
            bytes,
            identity: 41,
            generation: 2,
            length: 1,
        }
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn actual_append_bytes_commit() {
        let mut owner = fixture();
        let a: i64 = kani::any();
        let b: bool = kani::any();
        let before: [u8; 32] = owner.bytes.as_ref().try_into().unwrap();
        let row = owner
            .append(2, 1, &[Value::I64(a), Value::Bool(b)])
            .unwrap();
        let mut expected = before;
        expected[16..24].copy_from_slice(&a.to_le_bytes());
        expected[24] = u8::from(b);
        assert_eq!(owner.bytes.as_ref(), &expected);
        assert_eq!((owner.len(), owner.generation()), (2, 3));
        assert_eq!(
            row,
            Row {
                owner: 41,
                generation: 3,
                index: 1
            }
        );
        assert_eq!(owner.read_lease(row, 0).unwrap().read(), Value::I64(a));
        assert_eq!(owner.read_lease(row, 1).unwrap().read(), Value::Bool(b));
    }

    #[kani::proof]
    #[kani::unwind(40)]
    fn actual_append_bytes_reject() {
        let mut owner = fixture();
        let a: i64 = kani::any();
        let before: [u8; 32] = owner.bytes.as_ref().try_into().unwrap();
        // The first cell is valid. The second is invalid. No prefix write.
        assert_eq!(
            owner.append(2, 1, &[Value::I64(a), Value::I64(a)]),
            Err(Error::Kind)
        );
        assert_eq!(owner.bytes.as_ref(), &before);
        assert_eq!((owner.len(), owner.generation()), (1, 2));
        owner.generation = u64::MAX;
        assert_eq!(
            owner.append(u64::MAX, 1, &[Value::I64(a), Value::Bool(true)]),
            Err(Error::Exhausted)
        );
        assert_eq!(owner.bytes.as_ref(), &before);
        assert_eq!((owner.len(), owner.generation()), (1, u64::MAX));
    }
}
