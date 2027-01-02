//! Static runtime provider for emit-hosted-text-object-v1.
//! Build this file with rustc --edition 2024 --crate-type staticlib.
//! No compiler, JIT, interpreter, or scheduler thread is linked here.

// The JIT invocation helper is deliberately unused in this static provider;
// the same checked immutable region and text operations serve both paths.
#[allow(dead_code)]
#[path = "../src/linked_text_runtime.rs"]
mod text_runtime;

const TEXT_RUNTIME_FAILURE: i32 = 10;
const MAX_LITERAL_BYTES: i64 = 64 * 1024 * 1024;

#[unsafe(no_mangle)]
pub extern "C" fn atto_link_text_begin_v1() -> i32 {
    if text_runtime::begin_region() {
        0
    } else {
        TEXT_RUNTIME_FAILURE
    }
}

/// Seed one compiler-emitted immutable data object.
///
/// # Safety
/// `bytes` must refer to `length` readable bytes for this call. The generated
/// entry wrapper supplies pointers to its own static UTF-8 literals only.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn atto_link_text_seed_v1(bytes: *const u8, length: i64, handle: i64) -> i32 {
    if bytes.is_null() || !(0..=MAX_LITERAL_BYTES).contains(&length) || handle <= 0 {
        return TEXT_RUNTIME_FAILURE;
    }
    let Ok(length) = usize::try_from(length) else {
        return TEXT_RUNTIME_FAILURE;
    };
    let value = unsafe { std::slice::from_raw_parts(bytes, length) };
    match std::str::from_utf8(value) {
        Ok(text) if text_runtime::seed_literal(text, handle) => 0,
        _ => TEXT_RUNTIME_FAILURE,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn atto_link_text_end_v1() {
    text_runtime::end_region();
}

#[unsafe(no_mangle)]
pub extern "C" fn atto_link_text_concat_v1(left: i64, right: i64) -> i64 {
    text_runtime::concat(left, right)
}

#[unsafe(no_mangle)]
pub extern "C" fn atto_link_text_replace_literal_v1(
    source: i64,
    needle: i64,
    replacement: i64,
) -> i64 {
    text_runtime::replace(source, needle, replacement)
}
