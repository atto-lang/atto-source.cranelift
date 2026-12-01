//! Compatibility facade for semantic whole-object reuse.
//! The compiler, target ISA, and toolchain are fixed for a session.
use crate::incremental_object::ObjectSession;
pub use crate::incremental_object::Build;

pub struct SemanticObjectSession {
    inner: ObjectSession,
}

impl Default for SemanticObjectSession {
    fn default() -> Self {
        Self {
            inner: ObjectSession::semantic(),
        }
    }
}

impl SemanticObjectSession {
    pub fn build(&mut self, source: &str, cold: bool) -> Result<Build, String> {
        self.inner.build(source, cold)
    }
}
