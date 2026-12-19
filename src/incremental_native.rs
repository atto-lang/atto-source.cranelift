//! Compatibility facade for semantic whole-object reuse.
//! The compiler, target ISA, and toolchain are fixed for a session.
pub use crate::incremental_object::Build;
use crate::incremental_object::ObjectSession;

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
    /// Limit accounted source and object payload. The AST has its own
    /// frontend limits; this is not a resident-memory limit.
    pub fn with_byte_budget(budget: usize) -> Result<Self, String> {
        Ok(Self {
            inner: ObjectSession::semantic_with_byte_budget(budget)?,
        })
    }

    pub fn retained_bytes(&self) -> usize {
        self.inner.retained_bytes()
    }

    pub fn build(&mut self, source: &str, cold: bool) -> Result<Build, String> {
        self.inner.build(source, cold)
    }
}
