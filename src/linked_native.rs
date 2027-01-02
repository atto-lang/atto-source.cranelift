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
pub(crate) use closed_object::{
    COVERAGE_COUNTERS, counter_block, emit_closed_object, emit_coverage_object,
};
#[path = "linked_native_text_object.rs"]
mod hosted_text_object;
pub(crate) use hosted_text_object::emit_hosted_text_object;
#[path = "linked_native_consumer.rs"]
mod consumer;
pub(crate) use consumer::{emit_portable_consumer, emit_qualified_consumer};

// Only the generated metadata graph may request the wider helper cap.
pub(crate) fn emit_metadata_closed_object(program: &[ScalarFn]) -> Result<Vec<u8>, String> {
    if program.iter().any(|f| {
        (f.name == "main" && !f.params.is_empty())
            || (f.name != "main" && !f.name.starts_with("__atto_metadata_wrapper_v1_"))
    }) {
        return Err("E_METADATA_CLOSED".into());
    }
    closed_object::emit_closed_object_with_arity(program, 16)
}
