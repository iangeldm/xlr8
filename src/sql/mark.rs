//! Marks the character a PostgreSQL error points at (SPEC 37).

use crate::lint::{Diagnostic, DiagnosticSource, Severity};

/// A mark at the `position`-th character (1-based) of the statement that
/// starts at byte `at` of `text`, to the end of its word.
pub fn mark(text: &str, at: usize, position: u32, message: &str) -> Vec<Diagnostic> {
    let Some(statement) = text.get(at..) else {
        return Vec::new();
    };
    let offset = statement
        .char_indices()
        .nth(position.saturating_sub(1) as usize)
        .map_or(text.len(), |(i, _)| at + i);
    let before = &text[..offset];
    let line = before.matches('\n').count() as u32;
    let column = before[before.rfind('\n').map_or(0, |i| i + 1)..]
        .chars()
        .count() as u32;
    let width = text[offset..]
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .count()
        .max(1) as u32;
    vec![Diagnostic {
        severity: Severity::Error,
        start_line: line,
        start_col: column,
        end_line: line,
        end_col: column + width,
        message: message.to_owned(),
        code: None,
        source: DiagnosticSource::LocalSyntax("sql"),
    }]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_position_counts_characters_of_the_statement() {
        let text = "select 1;\nselect ñ, nope from t";
        let found = mark(text, 10, 11, "missing");
        assert_eq!((found[0].start_line, found[0].start_col), (1, 10));
        assert_eq!(found[0].end_col, 14);
        assert!(mark(text, 999, 1, "x").is_empty());
    }
}
