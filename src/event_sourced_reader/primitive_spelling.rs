//! Import-free primitive type names (atto-spec `automatic-prelude-v1`).
//! Tokenizers resolve an alias once, so every later type check, reserved-name
//! check and lowering sees one spelling. An alias never changes the width.
//! Keep this table in step with src/main/cpp/oreslang/frontend/PrimitiveSpelling.hpp.

/// The one spelling the compiler uses for a primitive type name.
/// Any other word is returned unchanged.
pub fn canonical(word: &str) -> &str {
    match word {
        "i64" | "int64" => "int",
        "int8" => "i8",
        "int16" => "i16",
        "int32" => "i32",
        "uint8" => "u8",
        "uint16" => "u16",
        "uint32" => "u32",
        "uint" | "uint64" => "u64",
        "boolean" => "bool",
        _ => word,
    }
}

/// `canonical`, except for a member name: `value.int64` names a member.
pub fn canonical_after<'a>(previous: Option<&str>, word: &'a str) -> &'a str {
    if previous == Some(".") {
        word
    } else {
        canonical(word)
    }
}

/// Primitive type names, in either spelling, cannot name a value.
pub fn is_type_name(word: &str) -> bool {
    matches!(
        canonical(word),
        "int" | "i8" | "i16" | "i32" | "u8" | "u16" | "u32" | "u64" | "bool"
    )
}

