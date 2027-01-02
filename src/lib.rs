//! Experimental trusted-host compiler API. The CLI has no cache authority.
//! Host callers must independently protect cache/authority directories,
//! compiler and toolchain identities, current pins and master keys.
//! No guest access, automatic registry trust or default CLI cache activation.

/// Pinned Rust host allocator substrate; not guest integration.
pub mod actor_arena;
pub mod actor_placement;
pub mod actor_scalar_profile_v1;
pub mod actor_slab_heap;
pub mod actor_slab_temporal_heap;
/// Host-only quota accounting shared with atto-source.rs.
pub mod actor_spawn_reservation;
/// Trusted host terminal drain gate; not guest scheduling or release authority.
pub mod actor_terminal_drain;
pub mod backend;
pub mod compiler_artifact_receipt;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod compiler_artifact_store;
pub mod compiler_cache_key;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod compiler_cache_key_policy;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod compiler_cache_ledger;
/// Bounded constructor rank planning; no native guest lowering yet.
pub mod constructor_delegation_rank;
/// Pinned public Rust finite ontology host candidate; no guest lowering or authority.
pub mod finite_ontology_v1;
#[path = "frontend_host.rs"]
pub mod frontend;
/// Host-only serialized task polling meter; no guest checkpoint lowering.
pub mod host_cooperation_gate;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod incremental_native;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod incremental_object;
pub mod isolate;
/// Checked host-side AoS/SoA/AoSoA physical layout arithmetic. No guest heap ABI.
pub mod layout;
/// Bounded lifetime host solver; not guest admission.
pub mod lifetime_regions_v1;
/// Object module that makes machine code on up to `--pthreads` threads.
pub mod parallel_object;
/// The `--pthreads=N` option of the compiler.
pub mod pthreads;
/// Trusted-host logical invocation admission, not guest scheduling.
pub mod receive_admission_v1;
pub mod sha256;
/// Restricted compiler-host identity-aware temporal CFG analysis.
pub mod temporal_identity_plan_v2;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub use compiler_artifact_store::{
    authority::Authority,
    session::{Build, NativeSession},
};

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
mod module_names;
// Host-only linked scalar compiler, not enabled by the default CLI cache.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[path = "functional_pipelines_host.rs"]
mod functional_pipelines;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[path = "linked_native_host.rs"]
mod linked_native;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub use compiler_artifact_store::linked_session::PersistentLinkedSession;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub use linked_native::aot_objects::{LinkedObjectSession, ObjectBuild};

// The linked AOT test module is compiled in both the binary and library
// test roots. Give it the same CFG projection and digest implementation
// without exporting a new production library API.
#[cfg(all(test, target_os = "linux", target_arch = "x86_64"))]
extern crate self as orescranelift;
#[cfg(all(test, target_os = "linux", target_arch = "x86_64"))]
mod index_scalar_cfg;

// The CFG projection uses the same checked declaration facts as the binary.
#[cfg(all(test, target_os = "linux", target_arch = "x86_64"))]
mod index_declarations_v1;

/// Compiler-host capture layout arithmetic, not guest dispatch.
pub mod cleanup_capture_map;

/// Pure phase-locked release arithmetic; not guest scheduler admission.
pub mod phase_locked_release;

/// Serialized host periodic cursor; no guest admission.
pub mod phase_locked_interval;

/// Trusted serialized virtual timer queue; not guest scheduling.
pub mod virtual_timer_host;

/// Advisory carrier locality ranking; not guest placement.
pub mod carrier_topology;

// Validated trusted-host provider API; raw export names remain internal.
mod namespace_provider;
pub use namespace_provider::{
    compile_arity as compile_namespace_provider, compile_portable as compile_portable_provider,
    compile_qualified as compile_qualified_provider,
};

/// Trusted host owner-backed scalar storage, not guest lowering.
pub mod owner_storage_v1;

/// Fixed trusted-host AOT cell kernels; not arbitrary guest pointer admission.
pub mod owner_storage_aot_v1;

/// Bounded host-locality selection and diagnostic counters.
pub mod locality_budget;

/// Fixed-capacity ready-slot list for serialized owner-lane dispatch.
pub mod ready_slots;

/// Bounded actor DATA host codec; no guest lowering or authority.
pub mod actor_adt_data_wire_v1;
/// Serialized validated DATA copy-admission host mailbox.
pub mod actor_adt_mailbox_v1;
/// Trusted host unary protocol authority; no compiled guest transition lowering.
pub mod protocol_session_ledger_v1;

/// Canonical host metadata codec; not resolver authority or cache admission.
pub mod incremental_declaration_id;

#[cfg(all(
    feature = "sqlite-native-host-v1",
    target_os = "linux",
    target_pointer_width = "64"
))]
pub mod sqlite_fenced_host_v1;

/// Opt-in closed scalar native object compiler with identity wrapper elision.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub use linked_native::compile_identity_wrappers;

// Trusted host-only protocol/physical receipt bridge; not guest lowering.
pub mod physical_receipt_registry_v1;
pub mod protocol_physical_bridge_v1;

/// Trusted host-only CPU execution credit prototype.
pub mod execution_credit_broker;

/// Owner-lane bounded byte framing; not guest lowering.
pub mod stdin_byte_framer;
/// Serialized descriptor-local stdin broker, not guest lowering.
pub mod stdin_descriptor_broker;

/// Bounded atomic storage for a trusted host scheduler.
#[cfg(target_has_atomic = "64")]
pub mod sharded_counter;
/// Trusted owner-lane stdin descriptor lease; not native guest lowering.
pub mod stdin_lease_host;

/// Fixed-capacity trusted native host ready queues; not guest lowering.
#[cfg(not(target_arch = "wasm32"))]
pub mod ready_lanes_host;

/// Trusted host pending index; caller owns synchronization and admission.
#[cfg(not(target_arch = "wasm32"))]
pub mod pending_index_host;

/// Trusted native wake admission; not guest lowering or scheduler integration.
#[cfg(not(target_arch = "wasm32"))]
pub mod wake_lanes_host;
