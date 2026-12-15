//! Actual per-function Cranelift JIT code generation for trusted, bounded
//! linked i64 modules. Each selected helper is a separate native function.
//!
//! Helper ABI: (i64 arguments...) -> (i64 value, i32 status).
//! Entry ABI:  (i64, i64, i64, i64, *mut i64) -> i32 status.
//! A nonzero status propagates unchanged; the entry output is stored only
//! after all checked arguments, helpers and local initializers succeed.
//! This JIT MUST NEVER be described as a hostile-tenant memory sandbox.

include!("linked_native_core.rs");
include!("linked_native_jit.rs");

#[path = "linked_native_object.rs"]
mod closed_object;
pub(crate) use closed_object::{emit_closed_object,emit_qualified_consumer,emit_portable_consumer};
