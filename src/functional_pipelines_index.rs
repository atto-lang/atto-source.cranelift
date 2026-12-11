/// Host-only source identity metadata from the same parser and lowered graph.
pub(crate) fn parse_index_native(source: &str) -> Result<(Vec<Fn>, IndexMetadata), String> {
    validate_source_envelope(source)?;
    let (functions, _, metadata) =
        Parser::new(source, LINKED_MAX_ARITY)?.parse_with_index_metadata()?;
    if requires_overflow_recovery(&functions) {
        return Err("E_LINK_OVERFLOW_INDEX_UNSUPPORTED".into());
    }
    Ok((functions, metadata))
}
