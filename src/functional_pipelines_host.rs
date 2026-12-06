// Host library shares scalar parsing; source-index projection is test-only here.
include!("functional_pipelines_core.rs");
#[cfg(test)]
include!("functional_pipelines_index.rs");
