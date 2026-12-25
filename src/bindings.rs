//! Keyboard shortcuts: the SPEC 03 defaults per platform plus the overrides
//! of `config.json` (SPEC 04).
//!
//! A shortcut matches the key without modifiers (`key_without_modifiers`)
//! and the exact set of modifiers, so it works the same on every keyboard
//! layout and Ctrl+Alt (AltGr) never triggers a Ctrl shortcut.

use std::collections::HashMap;

use winit::keyboard::{Key, NamedKey};

use crate::config::{ConfigWarning, KeybindingsConfig};
use crate::extensions::{ExtensionId, ExtensionSet};
use crate::input::Mods;
use crate::key_select::SelectStep;

/// What a shortcut does instead of sending the key to the PTY.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    Copy,
    Paste,
    /// Ctrl+C on Windows/Linux: copies if there is a selection, otherwise
    /// the key goes to the PTY as `^C`.
    CopyOrInterrupt,
    /// Ctrl+V on Windows/Linux (v0.16.0): pastes the clipboard's text;
    /// without text (an image) the key goes to the program as `^V`, so an
    /// agent can read the image itself.
    PasteOrLiteral,
    OpenSearch,
    ScrollPageUp,
    ScrollPageDown,
    ScrollTop,
    ScrollBottom,
    NewTab,
    NewTabWithProfile,
    CloseTab,
    NextTab,
    PrevTab,
    SelectTab1,
    SelectTab2,
    SelectTab3,
    SelectTab4,
    SelectTab5,
    SelectTab6,
    SelectTab7,
    SelectTab8,
    SelectTab9,
    RenameTab,
    ToggleSidebar,
    OpenPalette,
    /// The quick search in Files mode (SPEC 32).
    QuickOpen,
    /// Navigate to the previous command block (SPEC 08).
    PrevBlock,
    /// Navigate to the next command block (SPEC 08).
    NextBlock,
    /// Fuzzy search of the persistent history (SPEC 09); only in the input
    /// editor, elsewhere the key goes to the PTY.
    HistorySearch,
    /// Usage statistics panel (SPEC 09); palette and sidebar, no default
    /// shortcut.
    OpenStats,
    /// Pause/resume recording history and statistics for this session.
    PauseHistory,
    /// Empty the history (two-step confirmation in the palette).
    ClearHistory,
    /// Reset the usage statistics (two-step confirmation in the palette).
    ResetStats,
    /// Settings screen (SPEC 10).
    OpenSettings,
    /// Shows/hides the sidebar on its Files section (SPEC 13).
    ToggleFiles,
    /// The built-in browser panel (SPEC 14).
    OpenBrowser,
    /// Opens the viewed file, or the active tab's folder, in the external
    /// editor (SPEC 13).
    OpenInEditor,
    /// Larger terminal font for this session (SPEC 12).
    ZoomIn,
    /// Smaller terminal font for this session.
    ZoomOut,
    /// Back to `font.size`.
    ZoomReset,
    /// In the blocks view, scrolls the blocks out of sight like `clear`
    /// (they stay above). Elsewhere the key goes to the shell (SPEC 12).
    ClearScreen,
    /// Removes the blocks from the view for good (SPEC 12).
    ClearBlocks,
    /// Opens the sidebar on its Changes section and the first file's diff
    /// (SPEC 13).
    OpenChanges,
    /// Deletes the saved session (SPEC 14); palette and settings, no
    /// default shortcut.
    ClearSavedSession,
    /// Reopens the last closed terminal with its profile, folder and
    /// output (v0.17.0).
    ReopenClosedTab,
    /// Shows or hides the tools panel: Changes, Files and Browser in one
    /// panel with tabs (v0.17.0).
    TogglePanel,
    /// A new group of windows with one terminal (v0.17.0).
    NewGroup,
    /// Source Control (SPEC 17), no default shortcut: commit the message
    /// box.
    GitCommit,
    /// The branch picker.
    GitCheckout,
    /// Pull, then push.
    GitSync,
    GitFetch,
    /// The AI commit message.
    GitGenerateMessage,
    /// The Git Output window.
    GitOutput,
    /// Built-in code editor and Files CRUD actions (SPEC 18).
    EditorSave,
    EditorSaveAll,
    EditorCloseTab,
    EditorFindReplace,
    EditorToggleComment,
    FilesNewFile,
    FilesNewFolder,
    /// Built-in code editor diagnostics, formatting, and completions (SPEC 19).
    EditorNextProblem,
    EditorPrevProblem,
    EditorToggleProblems,
    EditorFormat,
    EditorRunLinter,
    EditorTriggerCompletion,
    /// Code folding (SPEC 22).
    EditorFold,
    EditorUnfold,
    EditorFoldAll,
    EditorUnfoldAll,
    /// Word wrap (v1.10.0); natively Alt+Z in the editor.
    EditorWordWrap,
    /// The palette of the color at the cursor (SPEC 40).
    EditorEditColor,
    /// Image viewer (SPEC 23); natively Ctrl+0 and Ctrl+1 there.
    ViewerZoomFit,
    ViewerZoomActual,
    /// SVG: image or code; natively Ctrl+Shift+V in a file view, where the
    /// terminal's paste cannot be.
    ViewerTogglePreview,
    /// The details panel of an image; natively Ctrl+Shift+I there.
    ViewerToggleDetails,
    /// The focused window alone in its session, or all of them again
    /// (SPEC 27).
    ToggleMaximizePane,
    /// Send the request of the focused endpoint window (SPEC 28).
    ApiSend,
    /// The API tab of the tools panel; no default combination.
    ToggleApiPanel,
    /// Turns Remote off (SPEC 29); no default combination.
    RemoteStop,
    /// Opens and closes the Project tab (SPEC 32).
    ToggleProjectPanel,
    /// Files › Search: find in every file of the project (SPEC 35).
    FindInProject,
    /// Halves the focused window side by side with a new terminal (SPEC 35).
    SplitRight,
    /// Halves the focused window, one on top of the other.
    SplitDown,
    /// The group's automatic tiling, with equal sizes.
    ResetLayout,
    /// SQL (SPEC 37): the selection or the statement at the cursor; only in
    /// a query window.
    SqlRun,
    /// Every statement of the query window.
    SqlRunAll,
    /// The SQL tab of the tools panel; no default combination.
    ToggleSqlPanel,
    /// Selecting in the terminal with the keyboard (SPEC 40).
    SelectWordLeft,
    SelectWordRight,
    SelectRowUp,
    SelectRowDown,
    SelectRowStart,
    SelectRowEnd,
    SelectScreenTop,
    SelectScreenBottom,
    /// The menu of `xlr8`, at the left of the title bar (SPEC 40).
    AppMenu,
    /// Opens the Extensions view, or closes it (SPEC 42).
    OpenExtensions,
}

impl Action {
    /// Taken only by a focused query window, so they can share a combination
    /// with a global action.
    pub fn is_sql_window(self) -> bool {
        matches!(self, Action::SqlRun | Action::SqlRunAll)
    }

    /// Whether this build has what the action drives.
    pub fn is_available(self) -> bool {
        cfg!(feature = "sql") || !(self.is_sql_window() || self == Action::ToggleSqlPanel)
    }

    /// The extension it belongs to (SPEC 42); `None`: the core.
    pub fn extension(self) -> Option<ExtensionId> {
        Some(match self {
            Action::ApiSend | Action::ToggleApiPanel => ExtensionId::Api,
            Action::SqlRun | Action::SqlRunAll | Action::ToggleSqlPanel => ExtensionId::Sql,
            Action::OpenBrowser => ExtensionId::Browser,
            Action::RemoteStop => ExtensionId::Remote,
            Action::EditorFormat | Action::EditorRunLinter => ExtensionId::Linters,
            Action::GitGenerateMessage => ExtensionId::AiCommit,
            _ => return None,
        })
    }

    /// Whether this build has it and its extension is in `on`.
    pub fn enabled(self, on: ExtensionSet) -> bool {
        self.is_available() && self.extension().is_none_or(|id| on.contains(id))
    }

    /// Whether it opens and closes a side panel or one of its tabs.
    pub fn is_panel(self) -> bool {
        matches!(
            self,
            Action::ToggleSidebar
                | Action::TogglePanel
                | Action::ToggleFiles
                | Action::OpenChanges
                | Action::ToggleProjectPanel
                | Action::ToggleApiPanel
                | Action::ToggleSqlPanel
                | Action::OpenBrowser
        )
    }

    /// How a `select_*` action extends the terminal's selection.
    pub fn extends(self) -> Option<SelectStep> {
        Some(match self {
            Action::SelectWordLeft => SelectStep::WordLeft,
            Action::SelectWordRight => SelectStep::WordRight,
            Action::SelectRowUp => SelectStep::RowUp,
            Action::SelectRowDown => SelectStep::RowDown,
            Action::SelectRowStart => SelectStep::RowStart,
            Action::SelectRowEnd => SelectStep::RowEnd,
            Action::SelectScreenTop => SelectStep::ScreenTop,
            Action::SelectScreenBottom => SelectStep::ScreenBottom,
            _ => return None,
        })
    }

    /// Total number of actions.
    pub const COUNT: usize = 99;

    /// Every action, in priority order: on a conflict the first one wins.
    pub const ALL: [Action; Self::COUNT] = [
        Action::Copy,
        Action::Paste,
        Action::CopyOrInterrupt,
        Action::PasteOrLiteral,
        Action::OpenSearch,
        Action::ScrollPageUp,
        Action::ScrollPageDown,
        Action::ScrollTop,
        Action::ScrollBottom,
        Action::NewTab,
        Action::NewTabWithProfile,
        Action::CloseTab,
        Action::NextTab,
        Action::PrevTab,
        Action::SelectTab1,
        Action::SelectTab2,
        Action::SelectTab3,
        Action::SelectTab4,
        Action::SelectTab5,
        Action::SelectTab6,
        Action::SelectTab7,
        Action::SelectTab8,
        Action::SelectTab9,
        Action::RenameTab,
        Action::ToggleSidebar,
        Action::OpenPalette,
        Action::QuickOpen,
        Action::PrevBlock,
        Action::NextBlock,
        Action::HistorySearch,
        Action::OpenStats,
        Action::PauseHistory,
        Action::ClearHistory,
        Action::ResetStats,
        Action::OpenSettings,
        Action::ToggleFiles,
        Action::OpenBrowser,
        Action::OpenInEditor,
        Action::ZoomIn,
        Action::ZoomOut,
        Action::ZoomReset,
        Action::ClearScreen,
        Action::ClearBlocks,
        Action::OpenChanges,
        Action::ClearSavedSession,
        Action::ReopenClosedTab,
        Action::TogglePanel,
        Action::NewGroup,
        Action::GitCommit,
        Action::GitCheckout,
        Action::GitSync,
        Action::GitFetch,
        Action::GitGenerateMessage,
        Action::GitOutput,
        Action::EditorSave,
        Action::EditorSaveAll,
        Action::EditorCloseTab,
        Action::EditorFindReplace,
        Action::EditorToggleComment,
        Action::FilesNewFile,
        Action::FilesNewFolder,
        Action::EditorNextProblem,
        Action::EditorPrevProblem,
        Action::EditorToggleProblems,
        Action::EditorFormat,
        Action::EditorRunLinter,
        Action::EditorTriggerCompletion,
        Action::EditorFold,
        Action::EditorUnfold,
        Action::EditorFoldAll,
        Action::EditorUnfoldAll,
        Action::EditorWordWrap,
        Action::EditorEditColor,
        Action::ViewerZoomFit,
        Action::ViewerZoomActual,
        Action::ViewerTogglePreview,
        Action::ViewerToggleDetails,
        Action::ToggleMaximizePane,
        Action::ApiSend,
        Action::ToggleApiPanel,
        Action::RemoteStop,
        Action::ToggleProjectPanel,
        Action::FindInProject,
        Action::SplitRight,
        Action::SplitDown,
        Action::ResetLayout,
        Action::SqlRun,
        Action::SqlRunAll,
        Action::ToggleSqlPanel,
        Action::SelectWordLeft,
        Action::SelectWordRight,
        Action::SelectRowUp,
        Action::SelectRowDown,
        Action::SelectRowStart,
        Action::SelectRowEnd,
        Action::SelectScreenTop,
        Action::SelectScreenBottom,
        Action::AppMenu,
        Action::OpenExtensions,
    ];

    /// Name in `config.json`.
    pub fn name(self) -> &'static str {
        match self {
            Action::Copy => "copy",
            Action::Paste => "paste",
            Action::CopyOrInterrupt => "copy_or_interrupt",
            Action::PasteOrLiteral => "paste_or_literal",
            Action::OpenSearch => "open_search",
            Action::ScrollPageUp => "scroll_page_up",
            Action::ScrollPageDown => "scroll_page_down",
            Action::ScrollTop => "scroll_top",
            Action::ScrollBottom => "scroll_bottom",
            Action::NewTab => "new_tab",
            Action::NewTabWithProfile => "new_tab_with_profile",
            Action::CloseTab => "close_tab",
            Action::NextTab => "next_tab",
            Action::PrevTab => "prev_tab",
            Action::SelectTab1 => "select_tab_1",
            Action::SelectTab2 => "select_tab_2",
            Action::SelectTab3 => "select_tab_3",
            Action::SelectTab4 => "select_tab_4",
            Action::SelectTab5 => "select_tab_5",
            Action::SelectTab6 => "select_tab_6",
            Action::SelectTab7 => "select_tab_7",
            Action::SelectTab8 => "select_tab_8",
            Action::SelectTab9 => "select_tab_9",
            Action::RenameTab => "rename_tab",
            Action::ToggleSidebar => "toggle_sidebar",
            Action::OpenPalette => "open_palette",
            Action::QuickOpen => "quick_open",
            Action::PrevBlock => "prev_block",
            Action::NextBlock => "next_block",
            Action::HistorySearch => "history_search",
            Action::OpenStats => "open_stats",
            Action::PauseHistory => "pause_history",
            Action::ClearHistory => "clear_history",
            Action::ResetStats => "reset_stats",
            Action::OpenSettings => "open_settings",
            Action::ToggleFiles => "toggle_files",
            Action::OpenBrowser => "open_browser",
            Action::OpenInEditor => "open_in_editor",
            Action::ZoomIn => "zoom_in",
            Action::ZoomOut => "zoom_out",
            Action::ZoomReset => "zoom_reset",
            Action::ClearScreen => "clear_screen",
            Action::ClearBlocks => "clear_blocks",
            Action::OpenChanges => "open_changes",
            Action::ClearSavedSession => "clear_saved_session",
            Action::ReopenClosedTab => "reopen_closed_tab",
            Action::TogglePanel => "toggle_panel",
            Action::NewGroup => "new_group",
            Action::GitCommit => "git_commit",
            Action::GitCheckout => "git_checkout",
            Action::GitSync => "git_sync",
            Action::GitFetch => "git_fetch",
            Action::GitGenerateMessage => "git_generate_message",
            Action::GitOutput => "git_output",
            Action::EditorSave => "editor_save",
            Action::EditorSaveAll => "editor_save_all",
            Action::EditorCloseTab => "editor_close_tab",
            Action::EditorFindReplace => "editor_find_replace",
            Action::EditorToggleComment => "editor_toggle_comment",
            Action::FilesNewFile => "files_new_file",
            Action::FilesNewFolder => "files_new_folder",
            Action::EditorNextProblem => "editor_next_problem",
            Action::EditorPrevProblem => "editor_prev_problem",
            Action::EditorToggleProblems => "editor_toggle_problems",
            Action::EditorFormat => "editor_format",
            Action::EditorRunLinter => "editor_run_linter",
            Action::EditorTriggerCompletion => "editor_trigger_completion",
            Action::EditorFold => "editor_fold",
            Action::EditorUnfold => "editor_unfold",
            Action::EditorFoldAll => "editor_fold_all",
            Action::EditorUnfoldAll => "editor_unfold_all",
            Action::EditorWordWrap => "editor_word_wrap",
            Action::EditorEditColor => "editor_edit_color",
            Action::ViewerZoomFit => "viewer_zoom_fit",
            Action::ViewerZoomActual => "viewer_zoom_actual",
            Action::ViewerTogglePreview => "viewer_toggle_preview",
            Action::ViewerToggleDetails => "viewer_toggle_details",
            Action::ToggleMaximizePane => "toggle_maximize_pane",
            Action::ApiSend => "api_send",
            Action::ToggleApiPanel => "toggle_api_panel",
            Action::RemoteStop => "remote_stop",
            Action::ToggleProjectPanel => "toggle_project_panel",
            Action::FindInProject => "find_in_project",
            Action::SplitRight => "split_right",
            Action::SplitDown => "split_down",
            Action::ResetLayout => "reset_layout",
            Action::SqlRun => "sql_run",
            Action::SqlRunAll => "sql_run_all",
            Action::ToggleSqlPanel => "toggle_sql_panel",
            Action::SelectWordLeft => "select_word_left",
            Action::SelectWordRight => "select_word_right",
            Action::SelectRowUp => "select_row_up",
            Action::SelectRowDown => "select_row_down",
            Action::SelectRowStart => "select_row_start",
            Action::SelectRowEnd => "select_row_end",
            Action::SelectScreenTop => "select_screen_top",
            Action::SelectScreenBottom => "select_screen_bottom",
            Action::AppMenu => "app_menu",
            Action::OpenExtensions => "open_extensions",
        }
    }

    /// Human-readable title for the command palette.
    pub fn label(self) -> &'static str {
        match self {
            Action::Copy => "Copy",
            Action::Paste => "Paste",
            Action::CopyOrInterrupt => "Copy or Interrupt",
            Action::PasteOrLiteral => "Paste (or send ^V)",
            Action::OpenSearch => "Find in Terminal",
            Action::ScrollPageUp => "Scroll Page Up",
            Action::ScrollPageDown => "Scroll Page Down",
            Action::ScrollTop => "Scroll to Top",
            Action::ScrollBottom => "Scroll to Bottom",
            Action::NewTab => "New Terminal",
            Action::NewTabWithProfile => "New Terminal with Profile...",
            Action::CloseTab => "Close Terminal",
            Action::NextTab => "Next Tab",
            Action::PrevTab => "Previous Tab",
            Action::SelectTab1 => "Go to Tab 1",
            Action::SelectTab2 => "Go to Tab 2",
            Action::SelectTab3 => "Go to Tab 3",
            Action::SelectTab4 => "Go to Tab 4",
            Action::SelectTab5 => "Go to Tab 5",
            Action::SelectTab6 => "Go to Tab 6",
            Action::SelectTab7 => "Go to Tab 7",
            Action::SelectTab8 => "Go to Tab 8",
            Action::SelectTab9 => "Go to Last Tab (9)",
            Action::RenameTab => "Rename Tab",
            Action::ToggleSidebar => "Toggle Sessions",
            Action::OpenPalette => "Command Palette",
            Action::QuickOpen => "Quick Open",
            Action::PrevBlock => "Previous Block",
            Action::NextBlock => "Next Block",
            Action::HistorySearch => "Search History",
            Action::OpenStats => "Stats",
            Action::PauseHistory => "Pause history",
            Action::ClearHistory => "Clear history",
            Action::ResetStats => "Reset statistics",
            Action::OpenSettings => "Settings",
            Action::ToggleFiles => "Files",
            Action::OpenBrowser => "Browser",
            Action::OpenInEditor => "Open in Editor",
            Action::ZoomIn => "Zoom In",
            Action::ZoomOut => "Zoom Out",
            Action::ZoomReset => "Reset Zoom",
            Action::ClearScreen => "Clear Screen",
            Action::ClearBlocks => "Clear Blocks",
            Action::OpenChanges => "Source Control",
            Action::ClearSavedSession => "Clear Saved Session",
            Action::ReopenClosedTab => "Reopen Closed Terminal",
            Action::TogglePanel => "Toggle Tools Panel",
            Action::NewGroup => "New Group",
            Action::GitCommit => "Git: Commit",
            Action::GitCheckout => "Git: Checkout to\u{2026}",
            Action::GitSync => "Git: Sync",
            Action::GitFetch => "Git: Fetch",
            Action::GitGenerateMessage => "Git: Generate Commit Message",
            Action::GitOutput => "Show Git Output",
            Action::EditorSave => "Editor: Save",
            Action::EditorSaveAll => "Editor: Save All",
            Action::EditorCloseTab => "Editor: Close Tab",
            Action::EditorFindReplace => "Editor: Find and Replace",
            Action::EditorToggleComment => "Editor: Toggle Comment",
            Action::FilesNewFile => "Files: New File",
            Action::FilesNewFolder => "Files: New Folder",
            Action::EditorNextProblem => "Editor: Next Problem",
            Action::EditorPrevProblem => "Editor: Previous Problem",
            Action::EditorToggleProblems => "Editor: Toggle Problems",
            Action::EditorFormat => "Editor: Format Document",
            Action::EditorRunLinter => "Editor: Run Linter",
            Action::EditorTriggerCompletion => "Editor: Trigger Word Completion",
            Action::EditorFold => "Editor: Fold",
            Action::EditorUnfold => "Editor: Unfold",
            Action::EditorFoldAll => "Editor: Fold All",
            Action::EditorUnfoldAll => "Editor: Unfold All",
            Action::EditorWordWrap => "Editor: Toggle Word Wrap",
            Action::EditorEditColor => "Editor: Edit Color",
            Action::ViewerZoomFit => "Viewer: Zoom to Fit",
            Action::ViewerZoomActual => "Viewer: Zoom to 100%",
            Action::ViewerTogglePreview => "Viewer: Toggle Preview",
            Action::ViewerToggleDetails => "Viewer: Toggle Details",
            Action::ToggleMaximizePane => "Maximize / Restore Window",
            Action::ApiSend => "API: Send",
            Action::ToggleApiPanel => "API: Open Panel",
            Action::SqlRun => "SQL: Run",
            Action::SqlRunAll => "SQL: Run All",
            Action::ToggleSqlPanel => "SQL: Open Panel",
            Action::SelectWordLeft => "Select: Word Left",
            Action::SelectWordRight => "Select: Word Right",
            Action::SelectRowUp => "Select: Row Up",
            Action::SelectRowDown => "Select: Row Down",
            Action::SelectRowStart => "Select: To Start of Row",
            Action::SelectRowEnd => "Select: To End of Row",
            Action::SelectScreenTop => "Select: To Top of Screen",
            Action::SelectScreenBottom => "Select: To Bottom of Screen",
            Action::AppMenu => "App Menu",
            Action::OpenExtensions => "Extensions",
            Action::RemoteStop => "Stop Remote",
            Action::ToggleProjectPanel => "Project: Open Panel",
            Action::FindInProject => "Find in Project",
            Action::SplitRight => "Split Right",
            Action::SplitDown => "Split Down",
            Action::ResetLayout => "Reset to Automatic Layout",
        }
    }

    /// 0-based tab index for `SelectTab1..=SelectTab9`.
    pub fn select_tab_index(self) -> Option<usize> {
        match self {
            Action::SelectTab1 => Some(0),
            Action::SelectTab2 => Some(1),
            Action::SelectTab3 => Some(2),
            Action::SelectTab4 => Some(3),
            Action::SelectTab5 => Some(4),
            Action::SelectTab6 => Some(5),
            Action::SelectTab7 => Some(6),
            Action::SelectTab8 => Some(7),
            Action::SelectTab9 => Some(8),
            _ => None,
        }
    }

    pub fn from_name(name: &str) -> Option<Action> {
        Action::ALL.into_iter().find(|a| a.name() == name)
    }
}

/// OS whose defaults and `keybindings` section apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Windows,
    Linux,
    Macos,
}

impl Platform {
    pub fn current() -> Self {
        if cfg!(windows) {
            Platform::Windows
        } else if cfg!(target_os = "macos") {
            Platform::Macos
        } else {
            Platform::Linux
        }
    }
}

/// Key of a shortcut, as reported without modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyId {
    /// A character key, lower case.
    Char(char),
    Named(NamedKey),
}

impl KeyId {
    /// The key of a winit event (use `key_without_modifiers`).
    pub fn from_key(key: &Key) -> Option<Self> {
        match key {
            Key::Named(named) => Some(KeyId::Named(*named)),
            Key::Character(s) => {
                let mut chars = s.chars();
                let c = chars.next()?;
                if chars.next().is_some() {
                    return None;
                }
                Some(match c.to_lowercase().next().unwrap_or(c) {
                    ' ' => KeyId::Named(NamedKey::Space),
                    c => KeyId::Char(c),
                })
            }
            _ => None,
        }
    }
}

/// Set of modifiers of a shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ModMask(u8);

impl ModMask {
    pub const NONE: ModMask = ModMask(0);
    pub const CTRL: ModMask = ModMask(1);
    pub const SHIFT: ModMask = ModMask(2);
    pub const ALT: ModMask = ModMask(4);
    pub const CMD: ModMask = ModMask(8);

    pub const fn with(self, other: ModMask) -> ModMask {
        ModMask(self.0 | other.0)
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn from_mods(mods: Mods) -> ModMask {
        let mut mask = ModMask::NONE;
        for (held, bit) in [
            (mods.ctrl(), ModMask::CTRL),
            (mods.shift(), ModMask::SHIFT),
            (mods.alt(), ModMask::ALT),
            (mods.super_key(), ModMask::CMD),
        ] {
            if held {
                mask = mask.with(bit);
            }
        }
        mask
    }
}

/// Shortcut table: one O(1) lookup per key press.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keymap {
    map: HashMap<(KeyId, ModMask), Action>,
    /// The query window's own ([`Action::is_sql_window`]).
    sql: HashMap<(KeyId, ModMask), Action>,
}

/// A key and its exact modifiers.
pub type Combo = (KeyId, ModMask);

impl Keymap {
    /// The SPEC 03 table of `platform`.
    pub fn defaults(platform: Platform) -> Self {
        Self::build(
            &default_combos(platform),
            ExtensionSet::all(),
            &mut Vec::new(),
        )
    }

    /// The defaults of `platform` with the overrides of `cfg`: the general
    /// map first, then the section of `platform`. Every section is
    /// validated; unknown actions and invalid combinations are warned about
    /// and leave the previous binding. An action of an extension that is not
    /// in `on` leaves its combination free.
    pub fn from_config(
        cfg: &KeybindingsConfig,
        platform: Platform,
        on: ExtensionSet,
        warnings: &mut Vec<ConfigWarning>,
    ) -> Self {
        let mut combos = default_combos(platform);
        // The general map first, so the OS section wins over it.
        let sections = [
            ("keybindings".to_owned(), &cfg.all, true),
            (
                "keybindings.windows".to_owned(),
                &cfg.windows,
                platform == Platform::Windows,
            ),
            (
                "keybindings.linux".to_owned(),
                &cfg.linux,
                platform == Platform::Linux,
            ),
            (
                "keybindings.macos".to_owned(),
                &cfg.macos,
                platform == Platform::Macos,
            ),
        ];
        for (prefix, map, applies) in sections {
            for (name, value) in map {
                let path = format!("{prefix}.{name}");
                let Some(action) = Action::from_name(name) else {
                    warnings.push(ConfigWarning::new(path, "unknown action, ignored"));
                    continue;
                };
                let combo = match value {
                    None => None,
                    Some(text) => match parse_combo(text) {
                        Ok(combo) => Some(combo),
                        Err(err) => {
                            warnings.push(ConfigWarning::new(
                                path,
                                format!("{err}; keeping the previous shortcut"),
                            ));
                            continue;
                        }
                    },
                };
                if applies {
                    combos[action_index(action)] = combo;
                }
            }
        }
        Self::build(&combos, on, warnings)
    }

    /// Map from `combos[i]` (the combination of `Action::ALL[i]`); on a
    /// conflict the earlier action keeps the combination.
    fn build(
        combos: &[Option<Combo>; Action::COUNT],
        on: ExtensionSet,
        warnings: &mut Vec<ConfigWarning>,
    ) -> Self {
        let mut map = HashMap::with_capacity(combos.len());
        let mut sql = HashMap::new();
        for (action, combo) in Action::ALL.into_iter().zip(combos) {
            let Some(combo) = *combo else {
                continue;
            };
            if !action.enabled(on) {
                continue;
            }
            let map = if action.is_sql_window() {
                &mut sql
            } else {
                &mut map
            };
            if let Some(first) = map.get(&combo) {
                let first: &Action = first;
                warnings.push(ConfigWarning::new(
                    format!("keybindings.{}", action.name()),
                    format!(
                        "{} is already bound to {}; ignored",
                        combo_to_config(combo),
                        first.name()
                    ),
                ));
                continue;
            }
            map.insert(combo, action);
        }
        Self { map, sql }
    }

    /// The query window's action bound to `key`, if any.
    #[cfg_attr(not(feature = "sql"), allow(dead_code))]
    pub fn lookup_sql(&self, key: &Key, mods: Mods) -> Option<Action> {
        let key = KeyId::from_key(key)?;
        self.sql.get(&(key, ModMask::from_mods(mods))).copied()
    }

    /// The action bound to `key` (the key without modifiers) with exactly
    /// `mods`, if any.
    pub fn lookup(&self, key: &Key, mods: Mods) -> Option<Action> {
        let key = KeyId::from_key(key)?;
        self.map.get(&(key, ModMask::from_mods(mods))).copied()
    }

    /// The action bound to `combo`, if any.
    pub fn action_for(&self, combo: Combo) -> Option<Action> {
        self.map.get(&combo).copied()
    }

    /// The combination bound to `action`, if any.
    pub fn combo_of(&self, action: Action) -> Option<Combo> {
        self.map
            .iter()
            .chain(&self.sql)
            .find(|&(_, &a)| a == action)
            .map(|(&combo, _)| combo)
    }

    /// Human-readable label of the shortcut currently bound to `action` for
    /// display in UI surfaces such as the command palette (e.g. `Ctrl+Shift+T`
    /// on Windows/Linux or `⌘T` on macOS).
    pub fn combo_label(&self, action: Action, platform: Platform) -> Option<String> {
        let combo = self.combo_of(action)?;
        Some(format_combo_label(combo, platform))
    }
}

impl Default for Keymap {
    fn default() -> Self {
        Self::defaults(Platform::current())
    }
}

fn action_index(action: Action) -> usize {
    Action::ALL
        .iter()
        .position(|&a| a == action)
        .unwrap_or_default()
}

/// Default shortcuts, indexed like [`Action::ALL`].
fn default_combos(platform: Platform) -> [Option<Combo>; Action::COUNT] {
    let ch = |c| KeyId::Char(c);
    let named = KeyId::Named;
    let shift = ModMask::SHIFT;
    let ctrl = ModMask::CTRL;
    let ctrl_shift = ModMask::CTRL.with(ModMask::SHIFT);
    let primary_single = match platform {
        Platform::Macos => ModMask::CMD,
        Platform::Windows | Platform::Linux => ctrl,
    };
    let fold_mods = match platform {
        Platform::Macos => ModMask::CMD.with(ModMask::ALT),
        Platform::Windows | Platform::Linux => ctrl_shift,
    };
    let (primary, secondary, copy_or_interrupt, paste_or_literal, tab_num_mod, rename_combo) =
        match platform {
            Platform::Macos => (
                ModMask::CMD,
                ModMask::CMD.with(ModMask::SHIFT),
                None,
                None,
                ModMask::CMD,
                (ch('r'), ModMask::CMD.with(ModMask::SHIFT)),
            ),
            Platform::Windows | Platform::Linux => (
                ctrl_shift,
                ctrl_shift,
                Some((ch('c'), ctrl)),
                Some((ch('v'), ctrl)),
                ctrl,
                (named(NamedKey::F2), ModMask::NONE),
            ),
        };
    let (word_select, edge_select) = match platform {
        Platform::Macos => (
            ModMask::ALT.with(ModMask::SHIFT),
            ModMask::CMD.with(ModMask::SHIFT),
        ),
        Platform::Windows | Platform::Linux => (ctrl_shift, ModMask::ALT.with(ModMask::SHIFT)),
    };
    [
        // SPEC 03/04
        Some((ch('c'), primary)),
        Some((ch('v'), primary)),
        copy_or_interrupt,
        paste_or_literal,
        Some((ch('f'), primary)),
        Some((named(NamedKey::PageUp), shift)),
        Some((named(NamedKey::PageDown), shift)),
        Some((named(NamedKey::Home), shift)),
        Some((named(NamedKey::End), shift)),
        // SPEC 07: tabs, sidebar, palette
        Some((ch('t'), primary)),
        Some((ch('n'), secondary)),
        Some((ch('w'), primary)),
        Some((named(NamedKey::Tab), ctrl)),
        Some((named(NamedKey::Tab), ctrl_shift)),
        Some((ch('1'), tab_num_mod)),
        Some((ch('2'), tab_num_mod)),
        Some((ch('3'), tab_num_mod)),
        Some((ch('4'), tab_num_mod)),
        Some((ch('5'), tab_num_mod)),
        Some((ch('6'), tab_num_mod)),
        Some((ch('7'), tab_num_mod)),
        Some((ch('8'), tab_num_mod)),
        Some((ch('9'), tab_num_mod)),
        Some(rename_combo),
        // SPEC 12: Ctrl+B (Cmd+B) shows and hides the sidebar.
        Some((ch('b'), primary_single)),
        Some((ch('p'), secondary)),
        // SPEC 32: quick_open wins over the shells' previous command.
        Some((ch('p'), primary_single)),
        // SPEC 08: block navigation
        Some((named(NamedKey::ArrowUp), tab_num_mod)),
        Some((named(NamedKey::ArrowDown), tab_num_mod)),
        // SPEC 09: history search (Ctrl+R on every platform)
        Some((ch('r'), ctrl)),
        // SPEC 09: statistics and history actions (palette/sidebar only)
        None,
        None,
        None,
        None,
        // SPEC 10: settings screen
        Some((ch(','), primary_single)),
        // SPEC 13: files (toggle_files), SPEC 14: browser (reserved),
        // SPEC 13: open_in_editor.
        Some((ch('e'), secondary)),
        Some((ch('b'), secondary)),
        Some((ch('o'), secondary)),
        // SPEC 12: zoom.
        Some((ch('='), primary_single)),
        Some((ch('-'), primary_single)),
        Some((ch('0'), primary_single)),
        // SPEC 12: clear (Ctrl+L on every platform, like the shells).
        Some((ch('l'), ctrl)),
        Some((ch('k'), primary)),
        // SPEC 13: open_changes (Ctrl+Shift+X since v0.17.0).
        Some((ch('x'), secondary)),
        // SPEC 14: clear_saved_session (palette and settings only).
        None,
        // v0.17.0: reopen_closed_tab, toggle_panel.
        match platform {
            Platform::Macos => Some((ch('t'), ModMask::CMD.with(ModMask::SHIFT))),
            Platform::Windows | Platform::Linux => Some((ch('t'), ctrl.with(ModMask::ALT))),
        },
        Some((ch('b'), primary_single.with(ModMask::ALT))),
        Some((ch('g'), secondary)),
        // SPEC 17: git_commit, git_checkout, git_sync, git_fetch,
        // git_generate_message, git_output (configurable, none by default).
        None,
        None,
        None,
        None,
        None,
        None,
        // SPEC 18: editor_* and files_new_* (editor shortcuts work natively
        // when the editor is focused; globally configurable without stealing
        // terminal keys).
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        // SPEC 19: editor diagnostics, formatting, and word completion
        // (native shortcuts when editor is focused; globally configurable).
        None,
        None,
        None,
        None,
        None,
        None,
        // SPEC 22: fold and unfold at the cursor; all of them from the
        // palette.
        Some((ch('['), fold_mods)),
        Some((ch(']'), fold_mods)),
        None,
        None,
        // v1.10.0: editor_word_wrap (Alt+Z in the editor).
        None,
        // SPEC 40: editor_edit_color.
        None,
        // SPEC 23: the viewer's own keys (Ctrl+0 is the font zoom's here, and
        // Ctrl+Shift+V the terminal's paste).
        None,
        None,
        None,
        None,
        // SPEC 27: Ctrl+Shift+Enter (Cmd+Shift+Enter on macOS).
        Some((named(NamedKey::Enter), secondary)),
        // SPEC 28: Ctrl+Enter (Cmd+Enter on macOS), only taken by an
        // endpoint window; the panel has no combination.
        Some((named(NamedKey::Enter), primary_single)),
        // v1.10.0: toggle_api_panel.
        Some((ch('a'), secondary)),
        // SPEC 29: `remote_stop` has no default combination.
        None,
        // SPEC 32: toggle_project_panel (its combination since v1.10.0).
        Some((ch('j'), secondary)),
        // SPEC 35: find_in_project (Ctrl+Alt+F, Cmd+Shift+F on macOS).
        match platform {
            Platform::Macos => Some((ch('f'), ModMask::CMD.with(ModMask::SHIFT))),
            Platform::Windows | Platform::Linux => Some((ch('f'), ctrl.with(ModMask::ALT))),
        },
        // SPEC 35: split_right, split_down (Ctrl+D is the shells' end of
        // input), reset_layout.
        match platform {
            Platform::Macos => Some((ch('d'), ModMask::CMD)),
            Platform::Windows | Platform::Linux => Some((ch('d'), ctrl.with(ModMask::ALT))),
        },
        match platform {
            Platform::Macos => Some((ch('d'), ModMask::CMD.with(ModMask::SHIFT))),
            Platform::Windows | Platform::Linux => Some((ch('s'), ctrl.with(ModMask::ALT))),
        },
        None,
        // SPEC 37: sql_run, sql_run_all (only taken by a query window) and
        // toggle_sql_panel, without a combination.
        Some((named(NamedKey::Enter), primary_single)),
        Some((named(NamedKey::Enter), secondary)),
        None,
        // SPEC 40: select_*, with Ctrl+Shift and Alt+Shift (Option+Shift and
        // Cmd+Shift on macOS).
        Some((named(NamedKey::ArrowLeft), word_select)),
        Some((named(NamedKey::ArrowRight), word_select)),
        Some((named(NamedKey::ArrowUp), word_select)),
        Some((named(NamedKey::ArrowDown), word_select)),
        Some((named(NamedKey::ArrowLeft), edge_select)),
        Some((named(NamedKey::ArrowRight), edge_select)),
        Some((named(NamedKey::ArrowUp), edge_select)),
        Some((named(NamedKey::ArrowDown), edge_select)),
        // app_menu.
        None,
        // open_extensions.
        None,
    ]
}

/// Whether a `Ctrl+Alt` key typed a character of its own: `AltGr` on that
/// keyboard (`AltGr+S` writes `ś` in Polish), so it is text and no shortcut.
pub fn types_text(logical: &Key, base: &Key, mods: Mods) -> bool {
    if !(mods.ctrl() && mods.alt()) {
        return false;
    }
    match (logical, base) {
        (Key::Character(typed), Key::Character(key)) => typed.to_lowercase() != key.to_lowercase(),
        _ => false,
    }
}

/// Parses a combination such as `"ctrl+shift+c"` (case-insensitive):
/// modifiers `ctrl`, `shift`, `alt`/`option`, `cmd`/`super`, then one key.
pub fn parse_combo(s: &str) -> Result<(KeyId, ModMask), String> {
    let lower = s.trim().to_lowercase();
    let mut parts: Vec<&str> = lower.split('+').map(str::trim).collect();
    // A trailing empty part means the key was "+" itself ("ctrl++").
    let key = match parts.pop() {
        Some("") if parts.last() == Some(&"") => {
            parts.pop();
            "plus"
        }
        Some("") | None => return Err(format!("{s:?} has no key")),
        Some(key) => key,
    };
    let mut mods = ModMask::NONE;
    for part in parts {
        let bit = match part {
            "ctrl" | "control" => ModMask::CTRL,
            "shift" => ModMask::SHIFT,
            "alt" | "option" => ModMask::ALT,
            "cmd" | "super" => ModMask::CMD,
            other => return Err(format!("unknown modifier {other:?} in {s:?}")),
        };
        mods = mods.with(bit);
    }
    let key = parse_key(key).ok_or_else(|| format!("unknown key in {s:?}"))?;
    Ok((key, mods))
}

fn parse_key(key: &str) -> Option<KeyId> {
    let named = |n| Some(KeyId::Named(n));
    match key {
        "pageup" => named(NamedKey::PageUp),
        "pagedown" => named(NamedKey::PageDown),
        "home" => named(NamedKey::Home),
        "end" => named(NamedKey::End),
        "insert" => named(NamedKey::Insert),
        "delete" => named(NamedKey::Delete),
        "up" => named(NamedKey::ArrowUp),
        "down" => named(NamedKey::ArrowDown),
        "left" => named(NamedKey::ArrowLeft),
        "right" => named(NamedKey::ArrowRight),
        "enter" => named(NamedKey::Enter),
        "tab" => named(NamedKey::Tab),
        "escape" => named(NamedKey::Escape),
        "space" => named(NamedKey::Space),
        "backspace" => named(NamedKey::Backspace),
        "plus" => Some(KeyId::Char('+')),
        "minus" => Some(KeyId::Char('-')),
        _ => {
            if let Some(n) = key.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
                return function_key(n).map(KeyId::Named);
            }
            let mut chars = key.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if c.is_ascii_alphanumeric() || c.is_ascii_punctuation() => {
                    Some(KeyId::Char(c))
                }
                _ => None,
            }
        }
    }
}

fn function_key(n: u8) -> Option<NamedKey> {
    use NamedKey::*;
    const KEYS: [NamedKey; 24] = [
        F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12, F13, F14, F15, F16, F17, F18, F19, F20,
        F21, F22, F23, F24,
    ];
    KEYS.get(usize::from(n).checked_sub(1)?).copied()
}

/// Formats `combo` for UI display (`Ctrl+Shift+T` on Windows/Linux, `⌘T` on macOS).
pub fn format_combo_label(combo: Combo, platform: Platform) -> String {
    let (key, mods) = combo;
    let mut out = String::new();
    match platform {
        Platform::Macos => {
            for (bit, sym) in [
                (ModMask::CTRL, "⌃"),
                (ModMask::ALT, "⌥"),
                (ModMask::SHIFT, "⇧"),
                (ModMask::CMD, "⌘"),
            ] {
                if mods.0 & bit.0 != 0 {
                    out.push_str(sym);
                }
            }
        }
        Platform::Windows | Platform::Linux => {
            for (bit, name) in [
                (ModMask::CTRL, "Ctrl+"),
                (ModMask::SHIFT, "Shift+"),
                (ModMask::ALT, "Alt+"),
                (ModMask::CMD, "Super+"),
            ] {
                if mods.0 & bit.0 != 0 {
                    out.push_str(name);
                }
            }
        }
    }
    match key {
        KeyId::Char(c) => out.push(c.to_ascii_uppercase()),
        KeyId::Named(named) => {
            let label = match named {
                NamedKey::PageUp => "PgUp",
                NamedKey::PageDown => "PgDn",
                NamedKey::Home => "Home",
                NamedKey::End => "End",
                NamedKey::Insert => "Ins",
                NamedKey::Delete => "Del",
                NamedKey::ArrowUp => "Up",
                NamedKey::ArrowDown => "Down",
                NamedKey::ArrowLeft => "Left",
                NamedKey::ArrowRight => "Right",
                NamedKey::Enter => "Enter",
                NamedKey::Tab => "Tab",
                NamedKey::Escape => "Esc",
                NamedKey::Space => "Space",
                NamedKey::Backspace => "Backspace",
                other => {
                    out.push_str(&format!("{other:?}"));
                    return out;
                }
            };
            out.push_str(label);
        }
    }
    out
}

/// A combination as `config.json` writes it (`"ctrl+shift+t"`, `"cmd+,"`,
/// `"f5"`); [`parse_combo`] reads it back to the same combination.
pub fn combo_to_config(combo: Combo) -> String {
    let (key, mods) = combo;
    let mut out = String::new();
    for (bit, name) in [
        (ModMask::CTRL, "ctrl+"),
        (ModMask::SHIFT, "shift+"),
        (ModMask::ALT, "alt+"),
        (ModMask::CMD, "cmd+"),
    ] {
        if mods.0 & bit.0 != 0 {
            out.push_str(name);
        }
    }
    let key = match key {
        KeyId::Char('+') => "plus".to_owned(),
        KeyId::Char(c) => c.to_lowercase().collect(),
        KeyId::Named(named) => match named {
            NamedKey::PageUp => "pageup".to_owned(),
            NamedKey::PageDown => "pagedown".to_owned(),
            NamedKey::Home => "home".to_owned(),
            NamedKey::End => "end".to_owned(),
            NamedKey::Insert => "insert".to_owned(),
            NamedKey::Delete => "delete".to_owned(),
            NamedKey::ArrowUp => "up".to_owned(),
            NamedKey::ArrowDown => "down".to_owned(),
            NamedKey::ArrowLeft => "left".to_owned(),
            NamedKey::ArrowRight => "right".to_owned(),
            NamedKey::Enter => "enter".to_owned(),
            NamedKey::Tab => "tab".to_owned(),
            NamedKey::Escape => "escape".to_owned(),
            NamedKey::Space => "space".to_owned(),
            NamedKey::Backspace => "backspace".to_owned(),
            other => match function_key_number(other) {
                Some(n) => format!("f{n}"),
                None => format!("{other:?}").to_lowercase(),
            },
        },
    };
    out.push_str(&key);
    out
}

/// `Some(n)` for `F1`–`F24`.
pub fn function_key_number(key: NamedKey) -> Option<u8> {
    (1..=24).find(|&n| function_key(n) == Some(key))
}

/// Whether `key` is a key the settings capture can bind: anything
/// [`parse_combo`] can read back.
pub fn is_bindable(key: KeyId) -> bool {
    parse_combo(&combo_to_config((key, ModMask::CTRL))).is_ok_and(|(k, _)| k == key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combo_to_config_round_trips() {
        for text in [
            "ctrl+shift+t",
            "cmd+,",
            "f5",
            "ctrl+plus",
            "alt+pageup",
            "shift+up",
            "ctrl+alt+cmd+delete",
            "ctrl+space",
            "f24",
        ] {
            let combo = parse_combo(text).unwrap();
            assert_eq!(combo_to_config(combo), text);
        }
        assert!(is_bindable(KeyId::Char('k')));
        assert!(is_bindable(KeyId::Named(NamedKey::F12)));
        assert!(!is_bindable(KeyId::Named(NamedKey::CapsLock)));
    }

    #[test]
    fn keymap_finds_actions_and_combos() {
        let map = Keymap::defaults(Platform::Windows);
        let combo = parse_combo("ctrl+shift+t").unwrap();
        assert_eq!(map.action_for(combo), Some(Action::NewTab));
        assert_eq!(map.combo_of(Action::NewTab), Some(combo));
        assert_eq!(map.combo_of(Action::OpenStats), None);
    }

    fn mods(shift: bool, ctrl: bool, alt: bool, cmd: bool) -> Mods {
        Mods {
            lshift: shift,
            lctrl: ctrl,
            lalt: alt,
            lsuper: cmd,
            ..Mods::default()
        }
    }

    fn ch(c: &str) -> Key {
        Key::Character(c.into())
    }

    const NONE: Mods = Mods {
        lshift: false,
        rshift: false,
        lctrl: false,
        rctrl: false,
        lalt: false,
        ralt: false,
        lsuper: false,
        rsuper: false,
        caps_lock: false,
        num_lock: false,
    };

    fn keymap(json: &str, platform: Platform) -> (Keymap, Vec<ConfigWarning>) {
        let mut warnings = Vec::new();
        let cfg = crate::config::parse_config(json, &mut warnings).expect("valid JSON");
        let map = Keymap::from_config(
            &cfg.keybindings,
            platform,
            ExtensionSet::all(),
            &mut warnings,
        );
        (map, warnings)
    }

    #[test]
    fn pc_defaults_reproduce_spec_03() {
        for platform in [Platform::Windows, Platform::Linux] {
            let map = Keymap::defaults(platform);
            let ctrl_shift = mods(true, true, false, false);
            let ctrl = mods(false, true, false, false);
            assert_eq!(map.lookup(&ch("c"), ctrl_shift), Some(Action::Copy));
            assert_eq!(map.lookup(&ch("v"), ctrl_shift), Some(Action::Paste));
            assert_eq!(map.lookup(&ch("f"), ctrl_shift), Some(Action::OpenSearch));
            assert_eq!(map.lookup(&ch("c"), ctrl), Some(Action::CopyOrInterrupt));
            assert_eq!(map.lookup(&ch("v"), ctrl), Some(Action::PasteOrLiteral));
            assert_eq!(map.lookup(&ch("f"), ctrl), None);
            assert_eq!(map.lookup(&ch("c"), NONE), None);
            // Cmd shortcuts do nothing on Windows/Linux.
            assert_eq!(map.lookup(&ch("c"), mods(false, false, false, true)), None);
        }
    }

    #[test]
    fn mac_defaults_reproduce_spec_03() {
        let map = Keymap::defaults(Platform::Macos);
        let cmd = mods(false, false, false, true);
        assert_eq!(map.lookup(&ch("c"), cmd), Some(Action::Copy));
        assert_eq!(map.lookup(&ch("v"), cmd), Some(Action::Paste));
        assert_eq!(map.lookup(&ch("f"), cmd), Some(Action::OpenSearch));
        // Ctrl+C is always ^C on macOS.
        assert_eq!(map.lookup(&ch("c"), mods(false, true, false, false)), None);
        assert_eq!(map.lookup(&ch("c"), mods(true, true, false, false)), None);
    }

    #[test]
    fn scroll_defaults_on_every_platform() {
        let shift = mods(true, false, false, false);
        for platform in [Platform::Windows, Platform::Linux, Platform::Macos] {
            let map = Keymap::defaults(platform);
            let named = |key, m| map.lookup(&Key::Named(key), m);
            assert_eq!(named(NamedKey::PageUp, shift), Some(Action::ScrollPageUp));
            assert_eq!(
                named(NamedKey::PageDown, shift),
                Some(Action::ScrollPageDown)
            );
            assert_eq!(named(NamedKey::Home, shift), Some(Action::ScrollTop));
            assert_eq!(named(NamedKey::End, shift), Some(Action::ScrollBottom));
            // Without Shift, or with more modifiers, the keys go to the app.
            assert_eq!(named(NamedKey::PageUp, NONE), None);
            assert_eq!(
                named(NamedKey::PageUp, mods(true, true, false, false)),
                None
            );
        }
    }

    #[test]
    fn altgr_does_not_trigger_ctrl_shortcuts() {
        let map = Keymap::defaults(Platform::Windows);
        assert_eq!(map.lookup(&ch("c"), mods(false, true, true, false)), None);
        assert_eq!(map.lookup(&ch("c"), mods(true, true, true, false)), None);
    }

    #[test]
    fn parse_combo_accepts_the_spec_examples() {
        assert_eq!(
            parse_combo("ctrl+shift+c"),
            Ok((KeyId::Char('c'), ModMask::CTRL.with(ModMask::SHIFT)))
        );
        assert_eq!(parse_combo("CMD+F"), Ok((KeyId::Char('f'), ModMask::CMD)));
        assert_eq!(
            parse_combo("shift+pageup"),
            Ok((KeyId::Named(NamedKey::PageUp), ModMask::SHIFT))
        );
        assert_eq!(
            parse_combo("ctrl+plus"),
            Ok((KeyId::Char('+'), ModMask::CTRL))
        );
        assert_eq!(parse_combo("ctrl++"), Ok((KeyId::Char('+'), ModMask::CTRL)));
        assert_eq!(
            parse_combo("option+super+f12"),
            Ok((KeyId::Named(NamedKey::F12), ModMask::ALT.with(ModMask::CMD)))
        );
        assert_eq!(parse_combo("ctrl+,"), Ok((KeyId::Char(','), ModMask::CTRL)));
        assert_eq!(
            parse_combo("space"),
            Ok((KeyId::Named(NamedKey::Space), ModMask::NONE))
        );
    }

    #[test]
    fn parse_combo_rejects_invalid_input() {
        for bad in [
            "", "ctrl+", "ctrl", "hyper+c", "ctrl+f25", "ctrl+f0", "ctrl+ab", "ctrl+é",
        ] {
            assert!(parse_combo(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn override_moves_a_shortcut() {
        let (map, warnings) = keymap(
            r#"{ "keybindings": { "open_search": "ctrl+f" } }"#,
            Platform::Windows,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let ctrl = mods(false, true, false, false);
        assert_eq!(map.lookup(&ch("f"), ctrl), Some(Action::OpenSearch));
        assert_eq!(map.lookup(&ch("f"), mods(true, true, false, false)), None);
    }

    #[test]
    fn invalid_combo_warns_and_keeps_default() {
        let (map, warnings) = keymap(
            r#"{ "keybindings": { "open_search": "ctrl+nope" } }"#,
            Platform::Windows,
        );
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].path, "keybindings.open_search");
        assert_eq!(
            map.lookup(&ch("f"), mods(true, true, false, false)),
            Some(Action::OpenSearch)
        );
    }

    #[test]
    fn unknown_action_warns() {
        let (map, warnings) = keymap(
            r#"{ "keybindings": { "fly_to_moon": "ctrl+t" } }"#,
            Platform::Windows,
        );
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].path, "keybindings.fly_to_moon");
        assert_eq!(map, Keymap::defaults(Platform::Windows));
    }

    #[test]
    fn null_disables_a_shortcut() {
        let (map, warnings) = keymap(
            r#"{ "keybindings": { "copy_or_interrupt": null } }"#,
            Platform::Windows,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(map.lookup(&ch("c"), mods(false, true, false, false)), None);
    }

    #[test]
    fn os_section_wins_only_on_its_os() {
        let json = r#"{ "keybindings": {
            "macos": { "open_search": "cmd+g" },
            "open_search": "ctrl+f"
        } }"#;
        let (mac, warnings) = keymap(json, Platform::Macos);
        assert!(warnings.is_empty(), "{warnings:?}");
        let cmd = mods(false, false, false, true);
        assert_eq!(mac.lookup(&ch("g"), cmd), Some(Action::OpenSearch));
        assert_eq!(mac.lookup(&ch("f"), mods(false, true, false, false)), None);

        let (pc, _) = keymap(json, Platform::Linux);
        assert_eq!(
            pc.lookup(&ch("f"), mods(false, true, false, false)),
            Some(Action::OpenSearch)
        );
        assert_eq!(pc.lookup(&ch("g"), cmd), None);
    }

    #[test]
    fn other_os_sections_are_still_validated() {
        let (map, warnings) = keymap(
            r#"{ "keybindings": { "macos": { "copy": "cmd+???" } } }"#,
            Platform::Windows,
        );
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].path, "keybindings.macos.copy");
        assert_eq!(map, Keymap::defaults(Platform::Windows));
    }

    #[test]
    fn the_preview_keys_keep_pasting_in_the_terminal() {
        // `viewer_toggle_preview` is the file view's own: Ctrl+Shift+V (Cmd+
        // Shift+V) stays unbound or a paste in the keymap (SPEC 23).
        for platform in [Platform::Windows, Platform::Linux, Platform::Macos] {
            let map = Keymap::defaults(platform);
            assert_eq!(map.combo_of(Action::ViewerTogglePreview), None);
        }
        let ctrl_shift = Mods::from_winit(
            &(winit::keyboard::ModifiersState::CONTROL | winit::keyboard::ModifiersState::SHIFT)
                .into(),
        );
        let map = Keymap::defaults(Platform::Windows);
        let key = Key::Character("v".into());
        assert_eq!(map.lookup(&key, ctrl_shift), Some(Action::Paste));
    }

    #[test]
    fn conflict_keeps_the_first_action() {
        // paste comes before open_search in Action::ALL.
        let (map, warnings) = keymap(
            r#"{ "keybindings": { "open_search": "ctrl+shift+v" } }"#,
            Platform::Windows,
        );
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].path, "keybindings.open_search");
        assert!(warnings[0].message.contains("paste"), "{}", warnings[0]);
        assert_eq!(
            map.lookup(&ch("v"), mods(true, true, false, false)),
            Some(Action::Paste)
        );
        assert_eq!(map.lookup(&ch("f"), mods(true, true, false, false)), None);
    }

    #[test]
    fn character_keys_match_case_insensitively() {
        // Some platforms report the shifted character even without mods.
        let map = Keymap::defaults(Platform::Windows);
        assert_eq!(
            map.lookup(&ch("C"), mods(true, true, false, false)),
            Some(Action::Copy)
        );
    }

    #[test]
    fn action_names_round_trip() {
        for action in Action::ALL {
            assert_eq!(Action::from_name(action.name()), Some(action));
        }
    }

    #[test]
    fn default_keymaps_have_zero_conflicts_on_all_platforms() {
        for platform in [Platform::Windows, Platform::Linux, Platform::Macos] {
            let mut warnings = Vec::new();
            let map = Keymap::build(
                &default_combos(platform),
                ExtensionSet::all(),
                &mut warnings,
            );
            assert!(
                warnings.is_empty(),
                "{platform:?} defaults had conflicts: {warnings:?}"
            );
            // SPEC 09: open_stats, pause_history, clear_history and
            // reset_stats have no default shortcut; nor clear_saved_session
            // (SPEC 14); nor the six git_* actions (SPEC 17); nor the seven
            // editor_*/files_new_* actions (SPEC 18); nor the six editor
            // diagnostics/formatting/completion actions (SPEC 19); nor
            // editor_fold_all and editor_unfold_all (SPEC 22); nor the two
            // viewer_* actions (SPEC 23); nor remote_stop (SPEC 29); nor
            // editor_word_wrap (v1.10.0); nor reset_layout (SPEC 35); nor
            // toggle_sql_panel (SPEC 37). sql_run and sql_run_all are the
            // query window's own map. Nor editor_edit_color and app_menu
            // (SPEC 40); nor open_extensions (SPEC 42), and without the browser
            // its shortcut is free.
            let unbound = if cfg!(feature = "browser") { 39 } else { 40 };
            let expected = match platform {
                // copy_or_interrupt and paste_or_literal are None on macOS.
                Platform::Macos => Action::COUNT - unbound - 2,
                Platform::Windows | Platform::Linux => Action::COUNT - unbound,
            };
            assert_eq!(map.map.len(), expected, "{platform:?}");
            let own = if cfg!(feature = "sql") { 2 } else { 0 };
            assert_eq!(map.sql.len(), own, "{platform:?}");
        }
    }

    #[test]
    fn spec_35_defaults() {
        let alt = |c: &str| (ch(c), mods(false, true, true, false));
        let pc = Keymap::defaults(Platform::Windows);
        for (action, key) in [
            (Action::FindInProject, "f"),
            (Action::SplitRight, "d"),
            (Action::SplitDown, "s"),
        ] {
            let (key, mods) = alt(key);
            assert_eq!(pc.lookup(&key, mods), Some(action));
        }
        // Ctrl+D and Ctrl+Shift+F stay with the shell and the terminal search.
        assert_eq!(pc.lookup(&ch("d"), mods(false, true, false, false)), None);
        assert_eq!(
            pc.lookup(&ch("f"), mods(true, true, false, false)),
            Some(Action::OpenSearch)
        );
        assert_eq!(pc.combo_of(Action::ResetLayout), None);
        let mac = Keymap::defaults(Platform::Macos);
        let cmd = mods(false, false, false, true);
        let cmd_shift = mods(true, false, false, true);
        assert_eq!(mac.lookup(&ch("d"), cmd), Some(Action::SplitRight));
        assert_eq!(mac.lookup(&ch("d"), cmd_shift), Some(Action::SplitDown));
        assert_eq!(mac.lookup(&ch("f"), cmd_shift), Some(Action::FindInProject));
    }

    #[test]
    fn spec_07_defaults_pc_and_macos() {
        let browser = cfg!(feature = "browser").then_some(Action::OpenBrowser);
        let ctrl = mods(false, true, false, false);
        let ctrl_shift = mods(true, true, false, false);
        let cmd = mods(false, false, false, true);
        let cmd_shift = mods(true, false, false, true);

        for platform in [Platform::Windows, Platform::Linux] {
            let map = Keymap::defaults(platform);
            assert_eq!(map.lookup(&ch("t"), ctrl_shift), Some(Action::NewTab));
            assert_eq!(
                map.lookup(&ch("n"), ctrl_shift),
                Some(Action::NewTabWithProfile)
            );
            assert_eq!(map.lookup(&ch("w"), ctrl_shift), Some(Action::CloseTab));
            assert_eq!(
                map.lookup(&Key::Named(NamedKey::Tab), ctrl),
                Some(Action::NextTab)
            );
            assert_eq!(
                map.lookup(&Key::Named(NamedKey::Tab), ctrl_shift),
                Some(Action::PrevTab)
            );
            assert_eq!(map.lookup(&ch("1"), ctrl), Some(Action::SelectTab1));
            assert_eq!(map.lookup(&ch("9"), ctrl), Some(Action::SelectTab9));
            assert_eq!(
                map.lookup(&Key::Named(NamedKey::F2), NONE),
                Some(Action::RenameTab)
            );
            assert_eq!(map.lookup(&ch("b"), ctrl), Some(Action::ToggleSidebar));
            assert_eq!(map.lookup(&ch("="), ctrl), Some(Action::ZoomIn));
            assert_eq!(map.lookup(&ch("-"), ctrl), Some(Action::ZoomOut));
            assert_eq!(map.lookup(&ch("0"), ctrl), Some(Action::ZoomReset));
            assert_eq!(map.lookup(&ch("l"), ctrl), Some(Action::ClearScreen));
            assert_eq!(map.lookup(&ch("k"), ctrl_shift), Some(Action::ClearBlocks));
            assert_eq!(map.lookup(&ch("p"), ctrl_shift), Some(Action::OpenPalette));
            assert_eq!(map.lookup(&ch("e"), ctrl_shift), Some(Action::ToggleFiles));
            assert_eq!(map.lookup(&ch("b"), ctrl_shift), browser);
            assert_eq!(map.lookup(&ch("o"), ctrl_shift), Some(Action::OpenInEditor));
            assert_eq!(map.lookup(&ch("x"), ctrl_shift), Some(Action::OpenChanges));
        }

        let mac = Keymap::defaults(Platform::Macos);
        assert_eq!(mac.lookup(&ch("t"), cmd), Some(Action::NewTab));
        assert_eq!(
            mac.lookup(&ch("n"), cmd_shift),
            Some(Action::NewTabWithProfile)
        );
        assert_eq!(mac.lookup(&ch("w"), cmd), Some(Action::CloseTab));
        assert_eq!(
            mac.lookup(&Key::Named(NamedKey::Tab), ctrl),
            Some(Action::NextTab)
        );
        assert_eq!(
            mac.lookup(&Key::Named(NamedKey::Tab), ctrl_shift),
            Some(Action::PrevTab)
        );
        assert_eq!(mac.lookup(&ch("1"), cmd), Some(Action::SelectTab1));
        assert_eq!(mac.lookup(&ch("9"), cmd), Some(Action::SelectTab9));
        assert_eq!(mac.lookup(&ch("r"), cmd_shift), Some(Action::RenameTab));
        assert_eq!(mac.lookup(&ch("b"), cmd), Some(Action::ToggleSidebar));
        assert_eq!(mac.lookup(&ch("p"), cmd_shift), Some(Action::OpenPalette));
        assert_eq!(mac.lookup(&ch("e"), cmd_shift), Some(Action::ToggleFiles));
        assert_eq!(mac.lookup(&ch("b"), cmd_shift), browser);
        assert_eq!(mac.lookup(&ch("o"), cmd_shift), Some(Action::OpenInEditor));
        assert_eq!(mac.lookup(&ch("x"), cmd_shift), Some(Action::OpenChanges));
    }

    #[test]
    fn combo_label_formats_per_platform_and_respects_null() {
        let win = Keymap::defaults(Platform::Windows);
        assert_eq!(
            win.combo_label(Action::NewTab, Platform::Windows)
                .as_deref(),
            Some("Ctrl+Shift+T")
        );
        assert_eq!(
            win.combo_label(Action::RenameTab, Platform::Windows)
                .as_deref(),
            Some("F2")
        );
        assert_eq!(
            win.combo_label(Action::NextTab, Platform::Windows)
                .as_deref(),
            Some("Ctrl+Tab")
        );
        assert_eq!(
            win.combo_label(Action::ScrollPageUp, Platform::Windows)
                .as_deref(),
            Some("Shift+PgUp")
        );

        let mac = Keymap::defaults(Platform::Macos);
        assert_eq!(
            mac.combo_label(Action::NewTab, Platform::Macos).as_deref(),
            Some("⌘T")
        );
        assert_eq!(
            mac.combo_label(Action::OpenPalette, Platform::Macos)
                .as_deref(),
            Some("⇧⌘P")
        );
        assert_eq!(
            mac.combo_label(Action::CopyOrInterrupt, Platform::Macos),
            None
        );

        let (disabled, warnings) = keymap(
            r#"{ "keybindings": { "open_palette": null } }"#,
            Platform::Windows,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            disabled.combo_label(Action::OpenPalette, Platform::Windows),
            None
        );
    }

    #[test]
    fn maximize_shortcut_has_no_collision_and_can_be_rebound() {
        for platform in [Platform::Windows, Platform::Linux, Platform::Macos] {
            let mut warnings = Vec::new();
            Keymap::build(
                &default_combos(platform),
                ExtensionSet::all(),
                &mut warnings,
            );
            assert!(warnings.is_empty(), "{platform:?}: {warnings:?}");
            let mods = match platform {
                Platform::Macos => "cmd+shift+enter",
                _ => "ctrl+shift+enter",
            };
            assert_eq!(
                Keymap::defaults(platform).combo_of(Action::ToggleMaximizePane),
                parse_combo(mods).ok()
            );
        }
        let (map, warnings) = keymap(
            r#"{ "keybindings": { "toggle_maximize_pane": "f9" } }"#,
            Platform::Windows,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            map.combo_of(Action::ToggleMaximizePane),
            parse_combo("f9").ok()
        );
    }

    #[test]
    fn api_send_has_ctrl_enter_to_itself() {
        for (platform, combo) in [
            (Platform::Windows, "ctrl+enter"),
            (Platform::Linux, "ctrl+enter"),
            (Platform::Macos, "cmd+enter"),
        ] {
            let map = Keymap::defaults(platform);
            let combo = parse_combo(combo).expect("combo");
            assert_eq!(map.action_for(combo), Some(Action::ApiSend));
        }
    }

    #[test]
    fn conflict_between_new_actions_warns_and_drops_lower_priority() {
        // new_tab comes before close_tab in Action::ALL.
        let (map, warnings) = keymap(
            r#"{ "keybindings": { "close_tab": "ctrl+shift+t" } }"#,
            Platform::Windows,
        );
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].path, "keybindings.close_tab");
        assert!(warnings[0].message.contains("new_tab"), "{}", warnings[0]);
        assert_eq!(
            map.lookup(&ch("t"), mods(true, true, false, false)),
            Some(Action::NewTab)
        );
        assert_eq!(map.combo_label(Action::CloseTab, Platform::Windows), None);
    }

    #[test]
    fn spec_08_block_navigation_defaults_pc_and_macos() {
        let ctrl = mods(false, true, false, false);
        let cmd = mods(false, false, false, true);

        for platform in [Platform::Windows, Platform::Linux] {
            let map = Keymap::defaults(platform);
            assert_eq!(
                map.lookup(&Key::Named(NamedKey::ArrowUp), ctrl),
                Some(Action::PrevBlock)
            );
            assert_eq!(
                map.lookup(&Key::Named(NamedKey::ArrowDown), ctrl),
                Some(Action::NextBlock)
            );
            assert_eq!(
                map.combo_label(Action::PrevBlock, platform).as_deref(),
                Some("Ctrl+Up")
            );
            assert_eq!(
                map.combo_label(Action::NextBlock, platform).as_deref(),
                Some("Ctrl+Down")
            );
        }

        let mac = Keymap::defaults(Platform::Macos);
        assert_eq!(
            mac.lookup(&Key::Named(NamedKey::ArrowUp), cmd),
            Some(Action::PrevBlock)
        );
        assert_eq!(
            mac.lookup(&Key::Named(NamedKey::ArrowDown), cmd),
            Some(Action::NextBlock)
        );
        // Ctrl+Up/Down do not trigger block navigation on macOS (Mission Control).
        assert_eq!(mac.lookup(&Key::Named(NamedKey::ArrowUp), ctrl), None);
        assert_eq!(mac.lookup(&Key::Named(NamedKey::ArrowDown), ctrl), None);
        assert_eq!(
            mac.combo_label(Action::PrevBlock, Platform::Macos)
                .as_deref(),
            Some("⌘Up")
        );
        assert_eq!(
            mac.combo_label(Action::NextBlock, Platform::Macos)
                .as_deref(),
            Some("⌘Down")
        );

        let (overridden, warnings) = keymap(
            r#"{ "keybindings": { "prev_block": "alt+up", "next_block": null } }"#,
            Platform::Windows,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            overridden.lookup(
                &Key::Named(NamedKey::ArrowUp),
                mods(false, false, true, false)
            ),
            Some(Action::PrevBlock)
        );
        assert_eq!(
            overridden.lookup(&Key::Named(NamedKey::ArrowDown), ctrl),
            None
        );
    }

    #[test]
    fn alt_gr_text_is_not_a_shortcut() {
        let key = |c: &str| Key::Character(c.into());
        let alt_gr = mods(false, true, true, false);
        assert!(types_text(&key("ś"), &key("s"), alt_gr));
        assert!(!types_text(&key("s"), &key("s"), alt_gr));
        assert!(!types_text(&key("S"), &key("s"), alt_gr));
        assert!(!types_text(
            &key("ś"),
            &key("s"),
            mods(false, true, false, false)
        ));
    }
}
