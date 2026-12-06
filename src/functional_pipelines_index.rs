/// Host-only source identity metadata from the same parser and lowered graph.
pub(crate) fn parse_index_native(source: &str) -> Result<(Vec<Fn>, IndexMetadata), String> {
    validate_source_envelope(source)?;
    let (functions, _, metadata) =
        Parser::new(source, LINKED_MAX_ARITY)?.parse_with_index_metadata()?;
    Ok((functions, metadata))
}
