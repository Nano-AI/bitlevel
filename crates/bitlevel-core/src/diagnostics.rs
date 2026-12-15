//! Unified diagnostics shared across schematic DRC, Verilog synthesis, assemblers, Tiny-C, and simulation.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Diagnostic severity level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Severity {
    Hint,
    Info,
    Warning,
    Error,
}

/// Which subsystem produced the diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SourceKind {
    Schematic,
    Verilog,
    Assembly,
    BitPio,
    TinyC,
    Testbench,
    Simulation,
}

/// 1-based line/column range and optional 0-based byte range in source text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Span {
    pub line: usize,
    pub col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub byte_start: usize,
    pub byte_end: usize,
}

impl Span {
    /// Construct a span covering a single line/column range.
    pub const fn new(
        line: usize,
        col: usize,
        end_line: usize,
        end_col: usize,
        byte_start: usize,
        byte_end: usize,
    ) -> Self {
        Self {
            line,
            col,
            end_line,
            end_col,
            byte_start,
            byte_end,
        }
    }

    /// Construct a point span at a 1-based `(line, col)`.
    pub const fn point(line: usize, col: usize) -> Self {
        Self {
            line,
            col,
            end_line: line,
            end_col: col,
            byte_start: 0,
            byte_end: 0,
        }
    }
}

/// Structured user-facing diagnostic with optional actionable hint and source location.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub severity: Severity,
    pub source: SourceKind,
    pub code: String,
    pub message: String,
    pub hint: Option<String>,
    pub span: Option<Span>,
    pub file: Option<String>,
}

impl Diagnostic {
    /// Create a new error diagnostic.
    pub fn error(
        source: SourceKind,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity: Severity::Error,
            source,
            code: code.into(),
            message: message.into(),
            hint: None,
            span: None,
            file: None,
        }
    }

    /// Create a new warning diagnostic.
    pub fn warning(
        source: SourceKind,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity: Severity::Warning,
            source,
            code: code.into(),
            message: message.into(),
            hint: None,
            span: None,
            file: None,
        }
    }

    /// Attach a source span.
    pub fn with_span(mut self, span: Span) -> Self {
        self.span = Some(span);
        self
    }

    /// Attach an educational hint or suggested fix.
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Attach a logical file path or name.
    pub fn with_file(mut self, file: impl Into<String>) -> Self {
        self.file = Some(file.into());
        self
    }

    /// Returns `true` if this diagnostic has `Severity::Error`.
    pub const fn is_error(&self) -> bool {
        matches!(self.severity, Severity::Error)
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sev = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
            Severity::Hint => "hint",
        };
        if let Some(span) = self.span {
            write!(
                f,
                "{sev}[{}] ({}:{}): {}",
                self.code, span.line, span.col, self.message
            )
        } else {
            write!(f, "{sev}[{}]: {}", self.code, self.message)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_formatting_and_serde() {
        let diag = Diagnostic::warning(
            SourceKind::Verilog,
            "HDL-W001",
            "Inferred latch for signal `out` in always_comb",
        )
        .with_span(Span::point(14, 5))
        .with_hint("Assign a default value to `out` before the `if`/`case` statement.");

        assert!(!diag.is_error());
        assert_eq!(
            diag.to_string(),
            "warning[HDL-W001] (14:5): Inferred latch for signal `out` in always_comb"
        );
        let json = serde_json::to_string(&diag).unwrap();
        let roundtrip: Diagnostic = serde_json::from_str(&json).unwrap();
        assert_eq!(roundtrip, diag);
    }
}
