//! Signature help bar and on-demand Quick Fix (`codeAction`) popup state (SPEC 26).

use super::protocol::{CodeActionItem, SignatureHelpInfo};
use crate::files::code_buffer::CursorPos;

/// What a view asked its language server for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskKind {
    Completion,
    /// `Ctrl+Shift+I`.
    Hover,
    /// The pointer resting on a word.
    MouseHover,
    Definition,
    Signature,
    CodeActions,
    /// The Quick Fixes that import the word `Ctrl+Space` was pressed on.
    ImportFixes,
}

#[derive(Debug, Clone, Copy)]
struct Ask {
    kind: AskKind,
    request_id: u64,
    doc_version: u64,
    cursor: CursorPos,
}

/// The last request of each kind a view is waiting for. An answer that comes
/// once the text or the cursor changed is dropped: a server can take 20 s to
/// start (SPEC 40).
#[derive(Debug, Clone, Default)]
pub struct Asks(Vec<Ask>);

impl Asks {
    pub fn add(&mut self, kind: AskKind, request_id: u64, doc_version: u64, cursor: CursorPos) {
        self.forget(kind);
        self.0.push(Ask {
            kind,
            request_id,
            doc_version,
            cursor,
        });
    }

    pub fn forget(&mut self, kind: AskKind) {
        self.0.retain(|a| a.kind != kind);
    }

    pub fn kind(&self, request_id: u64) -> Option<AskKind> {
        let ask = self.0.iter().find(|a| a.request_id == request_id)?;
        Some(ask.kind)
    }

    /// Whether the answer to `request_id` still applies. Asked only once.
    pub fn answered(&mut self, request_id: u64, doc_version: u64, cursor: CursorPos) -> bool {
        let Some(i) = self.0.iter().position(|a| a.request_id == request_id) else {
            return false;
        };
        self.0.swap_remove(i).applies(doc_version, cursor)
    }

    /// Whether something asked with a key at this cursor has no answer yet.
    pub fn waiting_at(&self, doc_version: u64, cursor: CursorPos) -> bool {
        self.0.iter().any(|a| {
            matches!(
                a.kind,
                AskKind::Hover | AskKind::Definition | AskKind::CodeActions
            ) && a.applies(doc_version, cursor)
        })
    }
}

impl Ask {
    fn applies(&self, doc_version: u64, cursor: CursorPos) -> bool {
        self.doc_version == doc_version
            // The pointer has its own place: moving it forgets the request.
            && (self.kind == AskKind::MouseHover || self.cursor == cursor)
    }
}

/// Compact signature help strip anchored above the editor cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureState {
    pub line: usize,
    pub byte_col: usize,
    #[allow(dead_code)]
    pub doc_version: u64,
    pub label: String,
    pub active_param: Option<String>,
}

/// Formats a [`SignatureHelpInfo`] into `(full_label, active_parameter_label)`.
pub fn format_signature(info: &SignatureHelpInfo) -> (String, Option<String>) {
    let active = info
        .active_parameter
        .and_then(|idx| info.parameter_labels.get(idx))
        .cloned();
    (info.label.clone(), active)
}

/// On-demand Quick Fix (`textDocument/codeAction`) popup triggered by `Ctrl+.`.
#[derive(Debug, Clone)]
pub struct CodeActionPopup {
    pub line: usize,
    pub byte_col: usize,
    pub actions: Vec<CodeActionItem>,
    pub selected: usize,
}

impl CodeActionPopup {
    pub fn move_selection(&mut self, delta: isize) {
        if self.actions.is_empty() {
            self.selected = 0;
            return;
        }
        let len = self.actions.len() as isize;
        self.selected = (self.selected as isize + delta).rem_euclid(len) as usize;
    }

    pub fn selected_action(&self) -> Option<&CodeActionItem> {
        self.actions.get(self.selected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_applies_only_where_it_was_asked() {
        let (here, there) = (CursorPos::new(3, 4), CursorPos::new(3, 5));
        let mut asks = Asks::default();
        asks.add(AskKind::Hover, 1, 7, here);
        assert!(asks.waiting_at(7, here) && !asks.waiting_at(7, there));
        assert!(asks.answered(1, 7, here));
        assert!(!asks.answered(1, 7, here), "answered once");

        asks.add(AskKind::Hover, 2, 7, here);
        assert!(!asks.answered(2, 7, there), "the cursor moved");
        asks.add(AskKind::Definition, 3, 7, here);
        assert!(!asks.answered(3, 8, here), "the text changed");

        asks.add(AskKind::MouseHover, 4, 7, here);
        assert!(!asks.waiting_at(7, here));
        assert!(asks.answered(4, 7, there));
        asks.add(AskKind::MouseHover, 5, 7, here);
        asks.forget(AskKind::MouseHover);
        assert!(!asks.answered(5, 7, here), "the pointer left");
    }

    #[test]
    fn a_new_request_replaces_the_one_of_its_kind() {
        let at = CursorPos::new(0, 0);
        let mut asks = Asks::default();
        asks.add(AskKind::Definition, 1, 0, at);
        asks.add(AskKind::Hover, 2, 0, at);
        asks.add(AskKind::Definition, 3, 0, at);
        assert!(!asks.answered(1, 0, at));
        assert!(asks.answered(2, 0, at) && asks.answered(3, 0, at));
    }

    #[test]
    fn formats_signature_with_active_parameter() {
        let info = SignatureHelpInfo {
            label: "fetchUser(id: string, includeRoles?: boolean): Promise<User>".to_owned(),
            active_parameter: Some(1),
            parameter_labels: vec!["id: string".to_owned(), "includeRoles?: boolean".to_owned()],
        };
        let (label, active) = format_signature(&info);
        assert!(label.starts_with("fetchUser("));
        assert_eq!(active.as_deref(), Some("includeRoles?: boolean"));
    }

    #[test]
    fn code_action_popup_wraps_selection() {
        let mut popup = CodeActionPopup {
            line: 2,
            byte_col: 4,
            actions: vec![
                CodeActionItem {
                    title: "Add import for User".to_owned(),
                    edits: Vec::new(),
                },
                CodeActionItem {
                    title: "Remove unused variable".to_owned(),
                    edits: Vec::new(),
                },
            ],
            selected: 0,
        };
        popup.move_selection(-1);
        assert_eq!(popup.selected, 1);
        assert_eq!(
            popup.selected_action().map(|a| a.title.as_str()),
            Some("Remove unused variable")
        );
        popup.move_selection(1);
        assert_eq!(popup.selected, 0);
    }
}
