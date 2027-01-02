//! Source positions and compiler diagnostics.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Pos {
    pub line: u32,
    pub col: u32,
}

/// A single fail-closed compiler diagnostic. `code` is a stable machine
/// readable identifier (for example `E_IMMUTABLE`); `message` is prose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub pos: Pos,
    pub code: &'static str,
    pub message: String,
    pub unresolved_identifier: Option<String>,
    pub detail: Option<Box<DiagnosticDetail>>,
}

/// Typed metadata supplied only at actual checker decision sites.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiagnosticDetail {
    TypeMismatch { expected: String, actual: String },
    MovedValueAccess,
}

impl Diagnostic {
    pub fn new(pos: Pos, code: &'static str, message: impl Into<String>) -> Self {
        Diagnostic {
            pos,
            code,
            message: message.into(),
            unresolved_identifier: None,
            detail: None,
        }
    }

    pub(crate) fn unresolved_value(pos: Pos, name: &str) -> Self {
        let mut d = Self::new(pos, "E_UNBOUND", format!("unknown name '{name}'"));
        d.unresolved_identifier = Some(name.to_owned());
        d
    }

    pub(crate) fn type_mismatch(mut self, expected: String, actual: String) -> Self {
        if expected != actual {
            self.detail = Some(Box::new(DiagnosticDetail::TypeMismatch { expected, actual }));
        }
        self
    }

    pub(crate) fn moved_value_access(mut self) -> Self {
        self.detail = Some(Box::new(DiagnosticDetail::MovedValueAccess));
        self
    }

    /// `E_CODE: message`, the format the playground displays.
    pub fn render(&self) -> String {
        format!("{}: {}", self.code, self.message)
    }
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}: {}", self.pos.line, self.pos.col, self.render())
    }
}
