//! Hover tooltip state, Go-to-Definition navigation stack (`Alt+←`), and
//! read-only external library path detection (SPEC 26).

use std::path::{Path, PathBuf};

/// Maximum number of locations kept in the Go-to-Definition jump stack.
const MAX_NAV_STACK: usize = 64;

/// A saved cursor location for `Alt+←` back-navigation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavLocation {
    /// The window it is in: a diff has the same file as the Files one.
    pub tab: Option<crate::event::TabId>,
    pub path: PathBuf,
    pub line: usize,
    pub byte_col: usize,
}

/// Bounded in-memory navigation stack for Go-to-Definition jumps.
#[derive(Debug, Default)]
pub struct NavStack {
    entries: Vec<NavLocation>,
}

impl NavStack {
    pub fn push(&mut self, loc: NavLocation) {
        if self.entries.last() == Some(&loc) {
            return;
        }
        self.entries.push(loc);
        if self.entries.len() > MAX_NAV_STACK {
            let drop_n = self.entries.len() - MAX_NAV_STACK;
            self.entries.drain(0..drop_n);
        }
    }

    pub fn pop(&mut self) -> Option<NavLocation> {
        self.entries.pop()
    }
}

/// Active hover tooltip card displayed in the code editor.
#[derive(Debug, Clone)]
pub struct HoverState {
    pub line: usize,
    pub byte_col: usize,
    #[allow(dead_code)]
    pub doc_version: u64,
    /// Formatted hover text (flattened for tests/accessibility).
    #[allow(dead_code)]
    pub text: String,
    /// Syntax-highlighted signature / type definition lines (e.g. `interface IProject`, `const SITE: { ... }`).
    pub code_lines: Vec<String>,
    /// Optional documentation prose lines shown beneath a divider.
    pub doc_lines: Vec<String>,
    #[allow(dead_code)]
    pub request_id: u64,
}

/// Splits raw LSP Markdown hover content into syntax-highlighted `code_lines`
/// (from fenced code blocks) and plain `doc_lines` (prose / JSDoc).
pub fn parse_hover_sections(raw: &str) -> (Vec<String>, Vec<String>) {
    let mut code_lines: Vec<String> = Vec::new();
    let mut doc_lines: Vec<String> = Vec::new();
    let mut in_fence = false;
    let mut saw_fence = false;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            saw_fence = true;
            continue;
        }
        if trimmed == "---" && !in_fence {
            continue;
        }
        if in_fence {
            if trimmed.is_empty() && code_lines.is_empty() {
                continue;
            }
            if code_lines.len() < 20 {
                code_lines.push(line.trim_end().to_owned());
            } else if code_lines.len() == 20 {
                code_lines.push("  \u{2026}".to_owned());
            }
        } else if !trimmed.is_empty() && doc_lines.len() < 8 {
            doc_lines.push(trimmed.to_owned());
        }
    }

    while code_lines.last().is_some_and(|l| l.trim().is_empty()) {
        code_lines.pop();
    }
    // Some LSP servers return plain code without markdown fences; treat it as code lines.
    if !saw_fence && code_lines.is_empty() && !doc_lines.is_empty() {
        code_lines = std::mem::take(&mut doc_lines);
    }
    (code_lines, doc_lines)
}

/// Cleans LSP Markdown hover content (fenced code blocks, excessive blank lines)
/// into a compact, readable multi-line string for the floating hover card.
pub fn format_hover_markdown(raw: &str) -> String {
    let (code_lines, doc_lines) = parse_hover_sections(raw);
    let mut all = code_lines;
    if !all.is_empty() && !doc_lines.is_empty() {
        all.push(String::new());
    }
    all.extend(doc_lines);
    all.join("\n")
}

/// Returns `true` when `path` belongs to third-party dependencies or standard
/// library sources (opened read-only when jumped to via Go-to-Definition).
#[allow(dead_code)]
pub fn is_readonly_external_path(path: &Path) -> bool {
    let s = path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    s.contains("/node_modules/")
        || s.contains("/.cargo/registry/")
        || s.contains("/rustlib/src/")
        || s.contains("/site-packages/")
        || s.starts_with("/usr/lib/")
        || s.starts_with("/usr/include/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nav_stack_deduplicates_caps_and_pops_lifo() {
        let mut stack = NavStack::default();
        let a = NavLocation {
            tab: None,
            path: PathBuf::from("/src/a.ts"),
            line: 10,
            byte_col: 4,
        };
        let b = NavLocation {
            tab: None,
            path: PathBuf::from("/src/b.ts"),
            line: 20,
            byte_col: 0,
        };
        stack.push(a.clone());
        stack.push(a.clone()); // deduplicated
        stack.push(b.clone());
        assert_eq!(stack.pop(), Some(b));
        assert_eq!(stack.pop(), Some(a));
        assert_eq!(stack.pop(), None);
    }

    #[test]
    fn formats_hover_markdown_and_detects_readonly_external_paths() {
        let raw = "```ts\nfunction getUser(id: string): Promise<User>\n```\n\nLoads a user by ID.";
        assert_eq!(
            format_hover_markdown(raw),
            "function getUser(id: string): Promise<User>\n\nLoads a user by ID."
        );
        assert!(is_readonly_external_path(Path::new(
            r"C:\proj\node_modules\typescript\lib\lib.es5.d.ts"
        )));
        assert!(!is_readonly_external_path(Path::new(
            r"C:\proj\src\index.ts"
        )));
    }
}
