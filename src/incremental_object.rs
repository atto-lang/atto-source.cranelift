//! Explicit bounded process-local host-native scalar object session.
//! No disk authority, imported package graphs, JIT or CLI activation.
const MAX_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub struct Build {
    pub bytes: Vec<u8>,
    pub reused: bool,
    pub retained: bool,
}

pub struct ObjectSession {
    prior: Option<(String, Vec<u8>)>,
    budget: usize,
}

impl Default for ObjectSession {
    fn default() -> Self {
        Self { prior: None, budget: MAX_BYTES }
    }
}

impl ObjectSession {
    /// A zero budget disables retention without changing compilation results.
    pub fn with_byte_budget(budget: usize) -> Result<Self, String> {
        if budget > MAX_BYTES {
            return Err("E_INCREMENTAL_BUDGET: maximum 4 MiB".into());
        }
        Ok(Self { prior: None, budget })
    }

    pub fn retained_bytes(&self) -> usize {
        self.prior.as_ref().map_or(0, |(s, b)| s.len() + b.len())
    }

    pub fn build(&mut self, source: &str, cold: bool) -> Result<Build, String> {
        if !cold
            && let Some((old, bytes)) = &self.prior
            && old == source
        {
            return Ok(Build { bytes: bytes.clone(), reused: true, retained: true });
        }
        // Current compiler owns admission and object generation. Never accept
        // caller-provided objects or retain unsuccessful compilation results.
        let parsed = crate::frontend::parse(source)?;
        let bytes = crate::backend::emit_object(&parsed)?;
        let retained = source.len().saturating_add(bytes.len()) <= self.budget;
        self.prior = if retained {
            Some((source.to_owned(), bytes.clone()))
        } else {
            None
        };
        Ok(Build { bytes, reused: false, retained })
    }
}
