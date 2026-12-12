//! Host-only linked native object generation; no JIT in the normal library lane.

include!("linked_native_core.rs");

#[path = "linked_aot_objects.rs"]
pub(crate) mod aot_objects;

#[cfg(test)]
include!("linked_native_jit.rs");

#[path = "linked_native_object.rs"]
mod closed_object;
#[path = "linked_native_wrapper_elision.rs"]
mod wrapper_elision;
pub use wrapper_elision::compile_identity_wrappers;
