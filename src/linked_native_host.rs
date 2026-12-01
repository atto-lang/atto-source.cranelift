//! Host-only linked native object generation; no JIT in the normal library lane.

include!("linked_native_core.rs");

#[path = "linked_aot_objects.rs"]
pub(crate) mod aot_objects;

#[cfg(test)]
include!("linked_native_jit.rs");
