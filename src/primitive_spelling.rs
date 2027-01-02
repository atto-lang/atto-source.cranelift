//! Import-free primitive type names (atto-spec `automatic-prelude-v1`).
//! Tokenizers resolve an alias once, so every later type check, reserved-name
//! check and lowering sees one spelling. An alias never changes the width.

/// The one spelling the compiler uses for a primitive type name.
/// Any other word is returned unchanged.
pub(crate) fn canonical(word: &str) -> &str {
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
pub(crate) fn canonical_after<'a>(previous: Option<&str>, word: &'a str) -> &'a str {
    if previous == Some(".") {
        word
    } else {
        canonical(word)
    }
}

/// Primitive type names, in either spelling, cannot name a value.
pub(crate) fn is_type_name(word: &str) -> bool {
    matches!(
        canonical(word),
        "int" | "i8" | "i16" | "i32" | "u8" | "u16" | "u32" | "u64" | "bool"
    )
}

#[cfg(test)]
mod tests {
    use super::{canonical, canonical_after, is_type_name};

    #[test]
    fn aliases_keep_their_width_and_other_words_are_untouched() {
        for (canonical_name, spellings) in [
            ("int", &["int", "i64", "int64"][..]),
            ("i8", &["i8", "int8"]),
            ("i16", &["i16", "int16"]),
            ("i32", &["i32", "int32"]),
            ("u8", &["u8", "uint8"]),
            ("u16", &["u16", "uint16"]),
            ("u32", &["u32", "uint32"]),
            ("u64", &["u64", "uint", "uint64"]),
            ("bool", &["bool", "boolean"]),
        ] {
            for spelling in spellings {
                assert_eq!(canonical(spelling), canonical_name);
                assert!(is_type_name(spelling));
            }
        }
        for word in ["Int64", "int128", "int_64", "Integer", "string", "x", ""] {
            assert_eq!(canonical(word), word);
            assert!(!is_type_name(word));
        }
        assert_eq!(canonical_after(Some("."), "int64"), "int64");
        assert_eq!(canonical_after(Some("("), "int64"), "int");
        assert_eq!(canonical_after(None, "int64"), "int");
    }
}
