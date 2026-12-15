//! Signature help bar and on-demand Quick Fix (`codeAction`) popup state (SPEC 26).

use super::protocol::{CodeActionItem, SignatureHelpInfo};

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
