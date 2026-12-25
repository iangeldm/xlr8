//! The quick search modal (SPEC 07, SPEC 32): actions, open tabs, shell
//! profiles, themes, files and commands with fuzzy search, in one of
//! [`PaletteMode`]'s modes, with a row of direct buttons.

use std::collections::BTreeMap;
use std::path::PathBuf;

use winit::window::CursorIcon;

use crate::bindings::Action;
use crate::config::theme::Theme;
use crate::event::TabId;
use crate::extensions::ExtensionId;
use crate::project::commands::CommandList;
use crate::project::files::FileIndex;
use crate::project::tasks::Task;
use crate::renderer::Renderer;
#[allow(unused_imports)]
use crate::ui::design::*;

use super::design::{
    BODY, CAPTION, Elevation, ICON_MD, ICON_SM, LABEL, SPACE, TITLE, TypeStyle, metric_control_h,
    metric_input_h, metric_row_h, radius_lg, radius_md,
};
use super::icons::Icon;
use super::layout::{Rect, rgba};
use super::palette_form::{Form, FormKind, QUOTE_SWITCH, SHOW_VALUE};
use super::primitives::UiDrawList;
use super::settings::fields::SettingsPage;
use super::state::{HitRegion, UiState, WidgetId};
use super::text::{TextCache, UiFont};
use super::widgets::{self, ButtonKind, Painter};

pub const MAX_VISIBLE_ROWS: usize = 10;
/// History commands listed by the Run mode.
const MAX_RUN_MATCHES: usize = 50;

/// Kind of item executable from the command palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteKind {
    Action(Action),
    /// An SSH host (SPEC 36), with everything needed to open it: the
    /// imported ones are only known while the palette is open.
    Ssh(Box<crate::shell::profiles::Profile>),
    /// A file of the project, relative to its root (SPEC 32).
    File(String),
    /// A saved command: its index in [`PaletteState::saved`].
    Command(usize),
    /// A project task: its index in [`PaletteState::tasks`].
    Task(usize),
    /// A command of the history, run when picked.
    Run(String),
    /// The title of a group of rows; never selected.
    Header,
    /// `Clear Recent Items`.
    ClearRecents,
    /// The only row of a file search without matches.
    Create(String),
    /// A command of the API client that is not a shortcut (SPEC 28).
    Api(crate::app::PaletteApi),
    #[cfg(feature = "sql")]
    Sql(crate::app::PaletteSql),
    Tab(TabId),
    Profile(String),
    Theme(String),
    /// Opens the settings screen on a page (SPEC 10).
    SettingsPage(SettingsPage),
    /// Shows the welcome screen again (SPEC 12).
    ShowWelcome,
    /// File explorer commands without a shortcut of their own (SPEC 13).
    Files(FilesCommand),
    /// `Open Port in Browser…`: the browser's address field (or the
    /// Browser menu with its port field without the built-in browser)
    /// (SPEC 14).
    OpenPort,
    /// Built-in browser and floating panel commands (SPEC 14).
    Browser(BrowserCommand),
    /// Source Control commands without an action of their own (SPEC 17).
    Git(GitCommand),
    /// A local text utility (SPEC 35).
    Utility(crate::utilities::UtilityKind),
}

impl PaletteKind {
    /// The extension it belongs to (SPEC 42); `None`: the core.
    pub fn extension(&self) -> Option<ExtensionId> {
        match self {
            PaletteKind::Action(action) => action.extension(),
            PaletteKind::SettingsPage(page) => page.extension(),
            PaletteKind::Ssh(_) => Some(ExtensionId::Ssh),
            PaletteKind::Api(_) => Some(ExtensionId::Api),
            #[cfg(feature = "sql")]
            PaletteKind::Sql(_) => Some(ExtensionId::Sql),
            PaletteKind::Files(
                FilesCommand::RestartLanguageServer
                | FilesCommand::StopAllLanguageServers
                | FilesCommand::GoToDefinition
                | FilesCommand::QuickFix,
            ) => Some(ExtensionId::LanguageServers),
            // The one that floats Files and Changes.
            PaletteKind::Browser(BrowserCommand::FloatExplorer) => None,
            PaletteKind::OpenPort | PaletteKind::Browser(_) => Some(ExtensionId::Browser),
            PaletteKind::Utility(_) => Some(ExtensionId::Utilities),
            _ => None,
        }
    }
}

/// Palette-only Source Control commands (SPEC 17); the others are
/// actions (`git_commit`, `git_checkout`…).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitCommand {
    CommitAmend,
    UndoLastCommit,
    CreateBranch,
    Pull,
    Push,
    Stash,
    PopLatestStash,
    InitRepository,
    Clone,
    PublishRepository,
}

impl GitCommand {
    pub const ALL: [GitCommand; 10] = [
        GitCommand::CommitAmend,
        GitCommand::UndoLastCommit,
        GitCommand::CreateBranch,
        GitCommand::Pull,
        GitCommand::Push,
        GitCommand::Stash,
        GitCommand::PopLatestStash,
        GitCommand::InitRepository,
        GitCommand::Clone,
        GitCommand::PublishRepository,
    ];

    pub fn title(self) -> &'static str {
        match self {
            GitCommand::CommitAmend => "Git: Commit (Amend)",
            GitCommand::UndoLastCommit => "Git: Undo Last Commit",
            GitCommand::CreateBranch => "Git: Create Branch\u{2026}",
            GitCommand::Pull => "Git: Pull",
            GitCommand::Push => "Git: Push",
            GitCommand::Stash => "Git: Stash",
            GitCommand::PopLatestStash => "Git: Pop Latest Stash",
            GitCommand::InitRepository => "Git: Initialize Repository",
            GitCommand::Clone => "Git: Clone\u{2026}",
            GitCommand::PublishRepository => "Git: Publish Repository",
        }
    }
}

/// Palette-only commands of the built-in browser and the floating panels
/// (SPEC 14).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserCommand {
    ToggleFloat,
    Reload,
    DevTools,
    NextViewport,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    CopyUrl,
    OpenExternal,
    ClearData,
    /// Unloads the page and shows the start page (SPEC 39).
    ClosePage,
    /// Files and Changes leave the sidebar (or go back to it).
    FloatExplorer,
}

impl BrowserCommand {
    pub const ALL: [BrowserCommand; 12] = [
        BrowserCommand::ToggleFloat,
        BrowserCommand::Reload,
        BrowserCommand::DevTools,
        BrowserCommand::NextViewport,
        BrowserCommand::ZoomIn,
        BrowserCommand::ZoomOut,
        BrowserCommand::ZoomReset,
        BrowserCommand::CopyUrl,
        BrowserCommand::OpenExternal,
        BrowserCommand::ClearData,
        BrowserCommand::ClosePage,
        BrowserCommand::FloatExplorer,
    ];

    pub fn title(self) -> &'static str {
        match self {
            BrowserCommand::ToggleFloat => "Browser: Float / Dock",
            BrowserCommand::Reload => "Browser: Reload",
            BrowserCommand::DevTools => "Browser: Open DevTools",
            BrowserCommand::NextViewport => "Browser: Next Viewport (Mobile, Tablet, Responsive)",
            BrowserCommand::ZoomIn => "Browser: Zoom In",
            BrowserCommand::ZoomOut => "Browser: Zoom Out",
            BrowserCommand::ZoomReset => "Browser: Reset Zoom",
            BrowserCommand::CopyUrl => "Browser: Copy URL",
            BrowserCommand::OpenExternal => "Browser: Open Page in System Browser",
            BrowserCommand::ClearData => "Browser: Clear Data and Reload",
            BrowserCommand::ClosePage => "Browser: Close Page",
            BrowserCommand::FloatExplorer => "Files: Float / Dock Files and Source Control",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            BrowserCommand::ToggleFloat => Icon::PictureInPicture,
            BrowserCommand::Reload => Icon::RotateCw,
            BrowserCommand::DevTools => Icon::Bug,
            BrowserCommand::NextViewport => Icon::Smartphone,
            BrowserCommand::ZoomIn => Icon::Plus,
            BrowserCommand::ZoomOut => Icon::Minus,
            BrowserCommand::ZoomReset => Icon::RotateCcw,
            BrowserCommand::CopyUrl => Icon::Copy,
            BrowserCommand::OpenExternal => Icon::ExternalLink,
            BrowserCommand::ClearData => Icon::Trash,
            BrowserCommand::ClosePage => Icon::Power,
            BrowserCommand::FloatExplorer => Icon::ListTree,
        }
    }
}

/// Palette-only commands of the file explorer, viewer and diff (SPEC 13).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilesCommand {
    /// Opens the active tab's folder in the external editor.
    OpenFolderInEditor,
    /// Shows the active tab's folder in the OS file manager.
    RevealCurrentFolder,
    /// Switches the diff view between inline and side by side.
    ToggleDiffLayout,
    /// Opens Settings › Files to manage per-language snippets (SPEC 26).
    ManageSnippets,
    /// Restarts the LSP server for the active file (SPEC 26).
    RestartLanguageServer,
    /// Stops all running LSP servers (SPEC 26).
    StopAllLanguageServers,
    /// Jumps to the definition of the symbol under the cursor (`F12`, SPEC 26).
    GoToDefinition,
    /// Requests on-demand LSP Quick Fixes (`Ctrl+.`, SPEC 26).
    QuickFix,
}

impl FilesCommand {
    pub const ALL: [FilesCommand; 8] = [
        FilesCommand::OpenFolderInEditor,
        FilesCommand::RevealCurrentFolder,
        FilesCommand::ToggleDiffLayout,
        FilesCommand::ManageSnippets,
        FilesCommand::RestartLanguageServer,
        FilesCommand::StopAllLanguageServers,
        FilesCommand::GoToDefinition,
        FilesCommand::QuickFix,
    ];

    pub fn title(self) -> &'static str {
        match self {
            FilesCommand::OpenFolderInEditor => "Open Folder in Editor",
            FilesCommand::RevealCurrentFolder => "Reveal Current Folder",
            FilesCommand::ToggleDiffLayout => "Diff: Toggle Inline/Side by Side",
            FilesCommand::ManageSnippets => "Editor: Manage Snippets",
            FilesCommand::RestartLanguageServer => "Editor: Restart Language Server",
            FilesCommand::StopAllLanguageServers => "Editor: Stop All Language Servers",
            FilesCommand::GoToDefinition => "Editor: Go to Definition",
            FilesCommand::QuickFix => "Editor: Quick Fix",
        }
    }
}

/// What the modal searches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteMode {
    /// The project's files.
    Files,
    /// Actions, terminals, profiles, themes and Settings pages.
    Actions,
    /// Commands of the history and the typed text.
    Run,
    /// Nothing is searched: a path is typed.
    Create { folder: bool },
    /// The fields of [`PaletteState::form`].
    Form,
    /// A text utility (SPEC 35).
    Utility,
}

impl PaletteMode {
    /// The label left of the field.
    pub fn label(self) -> &'static str {
        match self {
            PaletteMode::Files => "Files",
            PaletteMode::Actions => "Actions",
            PaletteMode::Run => "Run",
            PaletteMode::Create { .. } => "Create",
            PaletteMode::Form => "Command",
            PaletteMode::Utility => "Utility",
        }
    }

    fn placeholder(self) -> &'static str {
        match self {
            PaletteMode::Files => "Search files by name...",
            PaletteMode::Actions => "Type a command, tab, profile, or theme...",
            PaletteMode::Run => "Type a command to run...",
            PaletteMode::Create { folder: false } => "Path of the new file, like src/ui/new.rs",
            PaletteMode::Create { folder: true } => "Path of the new folder, like src/ui",
            PaletteMode::Form | PaletteMode::Utility => "",
        }
    }

    /// The mode a character typed in an empty field switches to.
    pub fn from_prefix(typed: &str) -> Option<PaletteMode> {
        match typed {
            ">" => Some(PaletteMode::Actions),
            "!" => Some(PaletteMode::Run),
            _ => None,
        }
    }
}

/// The direct buttons under the field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteButton {
    NewFile,
    NewFolder,
    RunCommand,
    NewTerminal,
    Settings,
}

impl PaletteButton {
    pub const ALL: [PaletteButton; 5] = [
        PaletteButton::NewFile,
        PaletteButton::NewFolder,
        PaletteButton::RunCommand,
        PaletteButton::NewTerminal,
        PaletteButton::Settings,
    ];

    pub fn title(self) -> &'static str {
        match self {
            PaletteButton::NewFile => "New File",
            PaletteButton::NewFolder => "New Folder",
            PaletteButton::RunCommand => "Run Command",
            PaletteButton::NewTerminal => "New Terminal",
            PaletteButton::Settings => "Settings",
        }
    }
}

/// One searchable entry in the command palette.
#[derive(Debug, Clone)]
pub struct PaletteEntry {
    pub kind: PaletteKind,
    pub category: &'static str,
    pub title: String,
    /// Muted text after the title: a file's folder.
    pub detail: Option<String>,
    pub shortcut: Option<String>,
    pub icon: Icon,
}

/// The row of an SSH profile. An empty `command`: there is no `ssh`.
pub fn ssh_entry(profile: crate::shell::profiles::Profile) -> PaletteEntry {
    let name = profile
        .name
        .strip_prefix(crate::ssh::IMPORTED_PREFIX)
        .unwrap_or(&profile.name);
    PaletteEntry {
        title: format!("New Tab: SSH: {name}"),
        icon: Icon::Server,
        category: "Profile",
        detail: None,
        shortcut: None,
        kind: PaletteKind::Ssh(Box::new(profile)),
    }
}

/// The row of a file: its name, then its folder.
pub fn file_entry(path: &str) -> PaletteEntry {
    let (folder, name) = match path.rsplit_once('/') {
        Some((folder, name)) => (Some(folder.to_owned()), name),
        None => (None, path),
    };
    PaletteEntry {
        kind: PaletteKind::File(path.to_owned()),
        category: "",
        title: name.to_owned(),
        detail: folder,
        shortcut: None,
        icon: Icon::FileCode,
    }
}

/// `text` in lines of at most `max` characters.
fn wrap_chars(text: &str, max: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    chars
        .chunks(max.max(1))
        .map(|line| line.iter().collect())
        .collect()
}

/// The title of a group of rows.
pub fn header_entry(title: &str) -> PaletteEntry {
    PaletteEntry {
        kind: PaletteKind::Header,
        category: "",
        title: title.to_owned(),
        detail: None,
        shortcut: None,
        icon: Icon::Terminal,
    }
}

/// A command of the history.
pub fn command_entry(command: &str) -> PaletteEntry {
    PaletteEntry {
        kind: PaletteKind::Run(command.to_owned()),
        category: "",
        title: command.to_owned(),
        detail: None,
        shortcut: None,
        icon: Icon::Terminal,
    }
}

/// Fuzzy subsequence match score (higher is better; `None` if not a match).
///
/// Rewards consecutive matches, word-boundary starts, and prefix matches while
/// mildly penalizing gaps and extra length so tighter matches rank first.
pub fn fuzzy_score(query: &str, text: &str) -> Option<i32> {
    FuzzyQuery::new(query).score(text, &mut Vec::new())
}

/// A query prepared once for scoring many texts ([`fuzzy_score`] without
/// per-text allocations: the caller lends a reusable buffer). Texts that are
/// not even a subsequence are rejected before any work.
#[derive(Debug, Clone)]
pub struct FuzzyQuery {
    q: Vec<char>,
}

impl FuzzyQuery {
    pub fn new(query: &str) -> Self {
        Self {
            q: query
                .trim()
                .chars()
                .filter(|c| !c.is_whitespace())
                .flat_map(char::to_lowercase)
                .collect(),
        }
    }

    /// Same score as [`fuzzy_score`]; `buf` is scratch space.
    pub fn score(&self, text: &str, buf: &mut Vec<char>) -> Option<i32> {
        let q = &self.q;
        if q.is_empty() {
            return Some(0);
        }
        // Cheap rejection: a match (subsequence or substring) needs every
        // query char in order.
        // ASCII text (the common case for commands) lowercases byte by byte,
        // with the same result as `char::to_lowercase`.
        let ascii = text.is_ascii();
        let mut qi = 0;
        let mut step = |c: char| {
            if c == q[qi] {
                qi += 1;
            }
            qi == q.len()
        };
        let found = if ascii {
            text.bytes()
                .any(|b| step(char::from(b.to_ascii_lowercase())))
        } else {
            text.chars().flat_map(char::to_lowercase).any(step)
        };
        if !found {
            return None;
        }
        buf.clear();
        if ascii {
            buf.extend(text.bytes().map(|b| char::from(b.to_ascii_lowercase())));
        } else {
            buf.extend(text.chars().flat_map(char::to_lowercase));
        }
        let t: &[char] = buf;
        if q.len() > t.len() {
            return None;
        }

        let is_boundary = |idx: usize| -> bool {
            idx == 0 || matches!(t[idx - 1], ' ' | '-' | '_' | '/' | '\\' | ':' | '.')
        };
        let mut best_sub: Option<i32> = None;
        for start in 0..=t.len() - q.len() {
            if t[start] == q[0] && t[start..start + q.len()] == q[..] {
                let mut s: i32 = if start == 0 {
                    (q.len() as i32) * 24 + 65
                } else if is_boundary(start) {
                    (q.len() as i32) * 24 + 45
                } else {
                    (q.len() as i32) * 12 + 8
                };
                s -= (start as i32).min(16);
                s -= (t.len() as i32) / 8;
                best_sub = Some(best_sub.map_or(s, |cur| cur.max(s)));
            }
        }

        let mut score: i32 = 0;
        let mut qi = 0;
        let mut streak: i32 = 0;
        let mut prev_match: Option<usize> = None;

        for (ti, &tc) in t.iter().enumerate() {
            if qi < q.len() && tc == q[qi] {
                score += 10;
                if ti == 0 {
                    score += 24;
                } else if is_boundary(ti) {
                    score += 20;
                }
                if prev_match.is_some_and(|p| p + 1 == ti) {
                    streak += 1;
                    score += 10 + streak * 2;
                } else {
                    if let Some(p) = prev_match {
                        score -= ((ti - p - 1) as i32).min(8);
                    }
                    streak = 0;
                }
                prev_match = Some(ti);
                qi += 1;
            }
        }

        if qi != q.len() {
            return best_sub;
        }
        score -= (t.len() as i32) / 8;
        Some(best_sub.map_or(score, |sub| sub.max(score)))
    }
}

/// Interactive state of the open command palette.
#[derive(Debug)]
pub struct PaletteState {
    /// The project whose files are searched.
    pub root: Option<PathBuf>,
    pub form: Option<Form>,
    /// The utility being used; it lives as long as the modal is open.
    pub utility: Option<Box<super::palette_utility::UtilityState>>,
    /// The saved commands listed in Actions mode.
    pub saved: CommandList,
    /// The project's tasks listed in Actions mode.
    pub tasks: Vec<Task>,
    /// The repository commands approved on this machine.
    pub approved: BTreeMap<String, u64>,
    /// History commands of the Run mode, best of the project first.
    pub commands: Vec<String>,
    /// The terminal where a command runs, for the footer.
    pub target: Option<String>,
    /// Why the typed path was refused; typing clears it.
    pub error: Option<String>,
    /// The groups listed above the rest while the field is empty.
    recent: Vec<PaletteEntry>,
    /// Recent files of the project, to break ties while searching.
    recent_files: Vec<String>,
    /// Every entry of the mode, without the groups.
    base: Vec<PaletteEntry>,
    /// Alive only while the Files mode has been used.
    pub index: Option<FileIndex>,
    pub mode: PaletteMode,
    /// The mode it opened in: `Backspace` on an empty field goes back to it.
    pub opened: PaletteMode,
    /// The direct button with the keyboard focus; `None`: the field.
    pub button: Option<usize>,
    pub query: String,
    pub entries: Vec<PaletteEntry>,
    pub filtered: Vec<usize>,
    pub selected: usize,
    pub scroll: usize,
    pub modal_rect: Rect,
    pub list_rect: Rect,
    /// Entry waiting for its second `Enter` (SPEC 09 two-step actions) and
    /// its original title.
    confirming: Option<(usize, String)>,
}

impl PaletteState {
    pub fn new(mode: PaletteMode, entries: Vec<PaletteEntry>) -> Self {
        let mut state = Self {
            recent: Vec::new(),
            recent_files: Vec::new(),
            base: entries,
            root: None,
            form: None,
            utility: None,
            saved: CommandList::default(),
            tasks: Vec::new(),
            approved: BTreeMap::new(),
            commands: Vec::new(),
            target: None,
            error: None,
            index: None,
            mode,
            opened: mode,
            button: None,
            query: String::new(),
            entries: Vec::new(),
            filtered: Vec::new(),
            selected: 0,
            scroll: 0,
            modal_rect: Rect::default(),
            list_rect: Rect::default(),
            confirming: None,
        };
        state.refilter();
        state
    }

    /// Shows another mode, with its entries and an empty field.
    pub fn switch(&mut self, mode: PaletteMode, entries: Vec<PaletteEntry>) {
        self.confirming = None;
        self.mode = mode;
        self.button = None;
        self.base = entries;
        self.recent.clear();
        self.query.clear();
        self.refilter();
    }

    /// `Tab` (`Shift+Tab` with `back`): the field, then each button, then
    /// the field again.
    pub fn cycle_focus(&mut self, back: bool) {
        let n = PaletteButton::ALL.len();
        let at = self.button.map_or(0, |i| i + 1);
        let next = (at + if back { n } else { 1 }) % (n + 1);
        self.button = next.checked_sub(1);
    }

    /// `←` / `→` between the buttons; `false` with the focus on the field.
    pub fn move_button(&mut self, right: bool) -> bool {
        let n = PaletteButton::ALL.len();
        let Some(i) = self.button else {
            return false;
        };
        self.button = Some((i + if right { 1 } else { n - 1 }) % n);
        true
    }

    pub fn has_theme(&self, name: &str) -> bool {
        self.base
            .iter()
            .any(|e| matches!(&e.kind, PaletteKind::Theme(n) if n.eq_ignore_ascii_case(name)))
    }

    /// Adds entries that arrived after opening; the selected one stays.
    pub fn extend(&mut self, entries: Vec<PaletteEntry>) {
        self.cancel_confirm();
        let (selected, scroll) = (self.filtered.get(self.selected).copied(), self.scroll);
        self.base.extend(entries);
        self.refilter();
        if let Some(at) = self.filtered.iter().position(|&i| Some(i) == selected) {
            self.selected = at;
            self.scroll = scroll;
            self.ensure_selected_visible();
        }
    }

    /// The hosts of `~/.ssh/config` and where `ssh` is (SPEC 36): the
    /// hosts go after the ones listed, in the same order as the menu.
    pub fn add_ssh(
        &mut self,
        imported: Vec<crate::shell::profiles::Profile>,
        program: Option<&std::path::Path>,
    ) {
        for entry in &mut self.base {
            if let PaletteKind::Ssh(profile) = &mut entry.kind {
                match program {
                    Some(program) => program.clone_into(&mut profile.command),
                    None => {
                        profile.command.clear();
                        entry.detail = Some(crate::ssh::NO_PROGRAM.to_owned());
                    }
                }
            }
        }
        let entries = imported
            .into_iter()
            .map(|mut profile| {
                match program {
                    Some(program) => program.clone_into(&mut profile.command),
                    None => profile.command.clear(),
                }
                let mut entry = ssh_entry(profile);
                entry.detail = Some(match program {
                    Some(_) => "~/.ssh/config".to_owned(),
                    None => crate::ssh::NO_PROGRAM.to_owned(),
                });
                entry
            })
            .collect();
        self.extend(entries);
    }

    /// The groups for an empty field and the recent files, read from disk
    /// after opening. The selection goes to the first row unless the user
    /// already moved it.
    pub fn set_recents(&mut self, rows: Vec<PaletteEntry>, files: Vec<String>) {
        let moved = self
            .selected_entry()
            .is_some_and(|_| self.selected > self.first_row());
        let kept = self
            .selected_entry()
            .map(|e| e.kind.clone())
            .filter(|_| moved);
        self.recent = rows;
        self.recent_files = files;
        self.refilter();
        if let Some(at) = self.position_of(kept.as_ref()) {
            self.selected = at;
            self.ensure_selected_visible();
        }
    }

    fn position_of(&self, kind: Option<&PaletteKind>) -> Option<usize> {
        let kind = kind?;
        self.filtered
            .iter()
            .position(|&i| self.entries.get(i).is_some_and(|e| e.kind == *kind))
    }

    fn is_header(&self, at: usize) -> bool {
        self.filtered
            .get(at)
            .and_then(|&i| self.entries.get(i))
            .is_some_and(|e| e.kind == PaletteKind::Header)
    }

    /// The first row that can be selected.
    fn first_row(&self) -> usize {
        (0..self.filtered.len())
            .find(|&at| !self.is_header(at))
            .unwrap_or(0)
    }

    /// The saved commands arrive after opening.
    pub fn set_saved(
        &mut self,
        list: CommandList,
        approved: BTreeMap<String, u64>,
        tasks: Vec<Task>,
    ) {
        let mut entries: Vec<PaletteEntry> = list
            .commands
            .iter()
            .enumerate()
            .map(|(i, (_, command))| PaletteEntry {
                kind: PaletteKind::Command(i),
                category: "Command",
                title: command.name.clone(),
                detail: Some(command.command.clone()),
                shortcut: None,
                icon: Icon::Terminal,
            })
            .collect();
        entries.extend(tasks.iter().enumerate().map(|(i, task)| PaletteEntry {
            kind: PaletteKind::Task(i),
            category: "Task",
            title: task.key.name.clone(),
            detail: Some(task.command.clone()),
            shortcut: None,
            icon: Icon::Terminal,
        }));
        self.saved = list;
        self.tasks = tasks;
        self.approved = approved;
        self.base
            .retain(|e| !matches!(e.kind, PaletteKind::Command(_) | PaletteKind::Task(_)));
        self.extend(entries);
    }

    /// Recomputes `filtered` using [`fuzzy_score`] over `category` + `title`.
    pub fn refilter(&mut self) {
        self.cancel_confirm();
        self.error = None;
        let empty = self.query.trim().is_empty();
        if self.mode == PaletteMode::Files {
            self.entries = if empty {
                self.recent.clone()
            } else {
                self.file_entries()
            };
            self.filtered = (0..self.entries.len()).collect();
        } else if self.mode == PaletteMode::Run {
            self.entries = self.run_entries();
            self.filtered = (0..self.entries.len()).collect();
        } else if empty {
            self.entries = self.recent.iter().chain(&self.base).cloned().collect();
            self.filtered = (0..self.entries.len()).collect();
        } else {
            self.entries = self.base.clone();
            let mut scored: Vec<(i32, usize)> = self
                .entries
                .iter()
                .enumerate()
                .filter(|(_, e)| e.kind != PaletteKind::Header)
                .filter_map(|(idx, e)| {
                    let title_score = fuzzy_score(&self.query, &e.title);
                    let combined = format!("{} {}", e.category, e.title);
                    let combined_score = fuzzy_score(&self.query, &combined).map(|s| s - 4);
                    let best = match (title_score, combined_score) {
                        (Some(a), Some(b)) => Some(a.max(b)),
                        (Some(a), None) => Some(a),
                        (None, Some(b)) => Some(b),
                        (None, None) => None,
                    }?;
                    Some((best, idx))
                })
                .collect();
            scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            self.filtered = scored.into_iter().map(|(_, idx)| idx).collect();
        }
        self.selected = self.first_row();
        self.scroll = 0;
    }

    /// The typed text first, then the history commands that match it, in
    /// their ranking.
    fn run_entries(&self) -> Vec<PaletteEntry> {
        let typed = self.query.trim();
        let q = FuzzyQuery::new(typed);
        let mut buf = Vec::new();
        let mut run = command_entry(typed);
        run.title = format!("Run `{typed}`");
        let matches = self
            .commands
            .iter()
            .filter(|c| c.as_str() != typed && q.score(c, &mut buf).is_some())
            .take(MAX_RUN_MATCHES)
            .map(|c| command_entry(c));
        std::iter::once(run).chain(matches).collect()
    }

    /// The line under the list: where a command runs, or that the index
    /// stopped at its cap.
    fn footer(&self) -> Option<String> {
        let runs = self.mode == PaletteMode::Run
            || matches!(
                self.selected_entry().map(|e| &e.kind),
                Some(PaletteKind::Run(_))
            );
        if runs {
            let enter = match &self.target {
                Some(terminal) => format!("Runs in {terminal}"),
                None => "Runs in a new terminal".to_owned(),
            };
            let new = if cfg!(target_os = "macos") {
                "Cmd+Enter"
            } else {
                "Ctrl+Enter"
            };
            return Some(format!("{enter}  \u{b7}  {new}: new terminal"));
        }
        let truncated =
            self.mode == PaletteMode::Files && self.index.as_ref().is_some_and(|i| i.truncated);
        truncated.then(|| "Index truncated".to_owned())
    }

    fn file_entries(&mut self) -> Vec<PaletteEntry> {
        let query = self.query.trim();
        let Some(index) = self.index.as_mut() else {
            return Vec::new();
        };
        let done = index.done;
        let mut rows: Vec<PaletteEntry> = index
            .matches(query, &self.recent_files)
            .into_iter()
            .map(file_entry)
            .collect();
        if rows.is_empty() && done {
            rows.push(PaletteEntry {
                kind: PaletteKind::Create(query.to_owned()),
                category: "",
                title: format!("Create file \u{ab}{query}\u{bb}"),
                detail: None,
                shortcut: None,
                icon: Icon::Plus,
            });
        }
        rows
    }

    /// More paths arrived: the results are rebuilt and the selected file
    /// stays selected.
    pub fn refresh_files(&mut self) {
        if self.mode != PaletteMode::Files {
            return;
        }
        let kept = self.selected_entry().map(|e| e.kind.clone());
        let (first, scroll) = (self.selected == self.first_row(), self.scroll);
        self.refilter();
        let at = self
            .filtered
            .iter()
            .position(|&i| self.entries.get(i).map(|e| &e.kind) == kept.as_ref());
        if let Some(at) = at.filter(|_| !first) {
            self.selected = at;
            self.scroll = scroll;
            self.ensure_selected_visible();
        }
    }

    /// Title and hint of an empty list.
    fn empty_text(&self) -> (&'static str, &'static str) {
        let indexing = self.index.as_ref().is_some_and(|i| !i.done);
        match self.mode {
            PaletteMode::Files if self.query.trim().is_empty() => {
                ("Search files", "Type part of a file name.")
            }
            PaletteMode::Files if indexing => {
                ("Indexing\u{2026}", "Results appear as they are found.")
            }
            PaletteMode::Files if self.index.as_ref().is_some_and(|i| i.truncated) => (
                "No matches",
                "Index truncated: the project has too many files to search them all.",
            ),
            PaletteMode::Files => ("No matches", "Try another part of the file name."),
            _ => (
                "No matches",
                "Try another word, or part of a tab, profile or theme name.",
            ),
        }
    }

    pub fn move_up(&mut self) {
        self.cancel_confirm();
        if self.filtered.is_empty() {
            return;
        }
        let n = self.filtered.len();
        for _ in 0..n {
            self.selected = (self.selected + n - 1) % n;
            if !self.is_header(self.selected) {
                break;
            }
        }
        self.ensure_selected_visible();
    }

    pub fn move_down(&mut self) {
        self.cancel_confirm();
        if self.filtered.is_empty() {
            return;
        }
        let n = self.filtered.len();
        for _ in 0..n {
            self.selected = (self.selected + 1) % n;
            if !self.is_header(self.selected) {
                break;
            }
        }
        self.ensure_selected_visible();
    }

    pub fn scroll_by(&mut self, delta_rows: isize) -> bool {
        let max_scroll = self.filtered.len().saturating_sub(MAX_VISIBLE_ROWS);
        let next = (self.scroll as isize + delta_rows).clamp(0, max_scroll as isize) as usize;
        if next == self.scroll {
            return false;
        }
        self.scroll = next;
        true
    }

    /// Selects the `filtered_idx`-th visible entry (a click); a different
    /// entry cancels a pending confirmation.
    pub fn select(&mut self, filtered_idx: usize) {
        if filtered_idx < self.filtered.len()
            && filtered_idx != self.selected
            && !self.is_header(filtered_idx)
        {
            self.cancel_confirm();
            self.selected = filtered_idx;
            self.ensure_selected_visible();
        }
    }

    /// Whether the selected entry already asked for confirmation.
    pub fn confirming_selected(&self) -> bool {
        let selected = self.filtered.get(self.selected).copied();
        self.confirming
            .as_ref()
            .is_some_and(|(idx, _)| Some(*idx) == selected)
    }

    /// First step of a two-step action: the selected row shows `text` and
    /// the palette stays open until a second `Enter`.
    pub fn ask_confirm(&mut self, text: String) {
        self.cancel_confirm();
        let Some(&idx) = self.filtered.get(self.selected) else {
            return;
        };
        if let Some(entry) = self.entries.get_mut(idx) {
            let original = std::mem::replace(&mut entry.title, text);
            self.confirming = Some((idx, original));
        }
    }

    /// Moving the selection (or typing) cancels a pending confirmation.
    fn cancel_confirm(&mut self) {
        if let Some((idx, title)) = self.confirming.take()
            && let Some(entry) = self.entries.get_mut(idx)
        {
            entry.title = title;
        }
    }

    pub fn selected_entry(&self) -> Option<&PaletteEntry> {
        let &entry_idx = self.filtered.get(self.selected)?;
        self.entries.get(entry_idx)
    }

    fn ensure_selected_visible(&mut self) {
        // With the group title above the row, when there is one.
        let top = self.selected.saturating_sub(1);
        let top = if self.is_header(top) {
            top
        } else {
            self.selected
        };
        if top < self.scroll {
            self.scroll = top;
        } else if self.selected >= self.scroll + MAX_VISIBLE_ROWS {
            self.scroll = self.selected + 1 - MAX_VISIBLE_ROWS;
        }
    }
}

/// The form in place of the search: a title, one field per row, the error or
/// what `Enter` does. Returns the modal's rectangle.
fn render_form(
    p: &mut Painter,
    form: &Form,
    ui: &UiState,
    viewport: Rect,
    hits: &mut Vec<HitRegion>,
) -> Rect {
    let t = *p.tokens();
    let style = p.design.elevation(Elevation::Overlay);
    if let Some(scrim) = style.scrim {
        p.rect(viewport, scrim, None, 0.0, viewport);
    }
    let margin = p.s(SPACE[7]);
    let pad = p.s(SPACE[5]);
    let gap = p.s(SPACE[3]);
    let modal_w = p
        .s(PALETTE_W)
        .min((viewport.w - margin).max(p.s(MIN_DIALOG_W)));
    let title_h = p.s(metric_input_h() + SPACE[3]);
    let label_h = p.s(CAPTION.line() + SPACE[1]);
    let field_h = p.s(metric_control_h());
    let block = label_h + field_h + gap;
    let hint_h = p.s(CAPTION.line() + SPACE[3] * 2.0);
    let width = modal_w - pad * 2.0;
    // The whole command, cut into lines: the shaper does not wrap.
    let mono = TypeStyle {
        font: UiFont::Mono,
        ..CAPTION
    };
    let line_h = p.s(CAPTION.line());
    let char_w = p.styled("0", mono, None).width.max(1.0);
    let preview = form
        .preview
        .as_deref()
        .map(|text| wrap_chars(text, (width / char_w) as usize));
    let preview_h = preview
        .as_ref()
        .map_or(0.0, |lines| lines.len() as f32 * line_h + gap);
    // Fields that do not fit scroll with the focus.
    let room = (viewport.h - margin - title_h - hint_h - preview_h).max(block);
    let shown = ((room / block) as usize).clamp(1, form.fields.len().max(1));
    let first = form.focus.saturating_sub(shown - 1);
    let shown = shown.min(form.fields.len());
    let switch_h = match form.kind {
        FormKind::Env { .. } => p.s(metric_row_h()),
        _ => 0.0,
    };
    let modal_h = title_h + shown as f32 * block + switch_h + preview_h + hint_h;
    let modal = Rect::new(
        (viewport.x + (viewport.w - modal_w) * 0.5).round(),
        (viewport.y + (viewport.h - modal_h) * 0.35)
            .max(viewport.y)
            .round(),
        modal_w,
        modal_h,
    );
    let radius = p.s(radius_lg());
    p.surface(modal, &style, radius, viewport);
    let title = p.styled(&form.title, BODY, Some(width));
    let fg = p.fg(1.0);
    p.emit_centered_y(&title, modal.x + pad, modal.y, title_h, fg, modal);
    let mut y = modal.y + title_h;
    for (i, field) in form.fields.iter().enumerate().skip(first).take(shown) {
        let label = p.styled(&field.label, CAPTION, Some(width));
        p.emit(&label, modal.x + pad, y, rgba(t.text_muted, 1.0), modal);
        let rect = Rect::new(modal.x + pad, y + label_h, width, field_h);
        let focused = i == form.focus;
        widgets::field_box(p, rect, focused, false, modal);
        // A hidden value: one dot per character, the caret among them.
        let dots;
        let mut text = field.edit.text.as_str();
        let mut edit = focused.then(|| field.edit.view());
        if form.hidden() {
            let count = |s: &str| "\u{2022}".repeat(s.chars().count());
            dots = count(text);
            edit = focused.then(|| widgets::EditView {
                text: &dots,
                cursor: count(&text[..field.edit.cursor]).len(),
                all_selected: field.edit.all_selected,
            });
            text = &dots;
        }
        widgets::field_text(p, rect, text, edit, field.hint, UiFont::Mono, modal);
        hits.push(HitRegion {
            id: WidgetId::PaletteField(i),
            rect,
            cursor: CursorIcon::Text,
            tooltip: None,
            enabled: true,
        });
        if let FormKind::Env { shown, .. } = form.kind {
            let eye = Rect::new(rect.right() - field_h, rect.y, field_h, field_h);
            let icon_px = p.s(ICON_SM);
            let icon = if shown { Icon::EyeOff } else { Icon::Eye };
            p.icon(icon, eye, icon_px, rgba(t.text_muted, 1.0), modal);
            hits.push(HitRegion {
                id: WidgetId::PaletteField(SHOW_VALUE),
                rect: eye,
                cursor: CursorIcon::Pointer,
                tooltip: Some(if shown { "Hide value" } else { "Show value" }.to_owned()),
                enabled: true,
            });
        }
        y += block;
    }
    if let FormKind::Env { quote, .. } = form.kind {
        let row = Rect::new(modal.x + pad, y, width, switch_h);
        let label = p.styled("Wrap in quotes", LABEL, Some(width));
        p.emit_centered_y(&label, row.x, row.y, row.h, p.fg(0.9), modal);
        let id = WidgetId::PaletteField(QUOTE_SWITCH);
        widgets::switch(p, ui, hits, row, quote, id, modal);
        if form.focus == QUOTE_SWITCH {
            let ring = rgba(t.focus, 1.0);
            p.ring(row, ring, p.hairline(), p.s(radius_md()), modal);
        }
        y += switch_h;
    }
    if let Some(lines) = &preview {
        for (i, text) in lines.iter().enumerate() {
            let shaped = p.styled(text, mono, Some(width));
            p.emit(
                &shaped,
                modal.x + pad,
                y + i as f32 * line_h,
                p.fg(1.0),
                modal,
            );
        }
        y += preview_h;
    }
    let submit = if matches!(form.kind, FormKind::Run { .. } | FormKind::Task { .. }) {
        "Enter: run  \u{b7}  Tab: next field  \u{b7}  Esc: cancel"
    } else {
        "Enter: save  \u{b7}  Tab: next field  \u{b7}  Esc: cancel"
    };
    let (hint, color) = match &form.error {
        Some(error) => (error.as_str(), t.error),
        None => (submit, t.text_muted),
    };
    let hint = p.styled(hint, CAPTION, Some(width));
    p.emit_centered_y(&hint, modal.x + pad, y, hint_h, rgba(color, 1.0), modal);
    modal
}

/// Renders the palette: level 3 dialog over a scrim, its search field, and
/// the results (selected row on `accent_soft`, shortcuts as keycaps), or an
/// empty state when nothing matches.
#[allow(clippy::too_many_arguments)]
pub fn render_palette(
    state: &mut PaletteState,
    ui_state: &UiState,
    theme: &Theme,
    viewport: Rect,
    scale: f32,
    renderer: &mut Renderer,
    text_cache: &mut TextCache,
    out: &mut UiDrawList,
    hits: &mut Vec<HitRegion>,
) {
    if viewport.w <= 0.0 || viewport.h <= 0.0 {
        state.modal_rect = Rect::default();
        state.list_rect = Rect::default();
        return;
    }
    if let Some(utility) = &mut state.utility {
        state.list_rect = Rect::default();
        out.finish_layer();
        let mut p = Painter::new(renderer, text_cache, out, theme, scale);
        state.modal_rect =
            super::palette_utility::render(&mut p, utility, ui_state, viewport, hits);
        return;
    }
    if let Some(form) = &state.form {
        state.list_rect = Rect::default();
        out.finish_layer();
        let mut p = Painter::new(renderer, text_cache, out, theme, scale);
        state.modal_rect = render_form(&mut p, form, ui_state, viewport, hits);
        return;
    }
    out.finish_layer();
    let mut p = Painter::new(renderer, text_cache, out, theme, scale);
    let t = *p.tokens();
    let style = p.design.elevation(Elevation::Overlay);
    if let Some(scrim) = style.scrim {
        p.rect(viewport, scrim, None, 0.0, viewport);
    }

    let margin = p.s(SPACE[7]);
    let modal_w = p
        .s(PALETTE_W)
        .min((viewport.w - margin).max(p.s(MIN_DIALOG_W)));
    let input_h = p.s(metric_input_h() + SPACE[3]);
    let row_h = p.s(metric_row_h());
    let list_pad = p.s(SPACE[2]);
    let line = p.hairline();
    let buttons_h = p.s(metric_control_h() + SPACE[3] * 2.0);
    let empty = state.filtered.is_empty();
    let list_h = if empty {
        p.s(LIST_EMPTY_H)
    } else {
        state.filtered.len().clamp(1, MAX_VISIBLE_ROWS) as f32 * row_h + list_pad * 2.0
    };
    let footer = state.footer();
    let footer_h = if footer.is_some() {
        p.s(CAPTION.line() + SPACE[2] * 2.0) + line
    } else {
        0.0
    };
    let modal_h = (input_h + line + buttons_h + line + list_h + footer_h)
        .min((viewport.h - margin).max(p.s(MIN_POPUP_W)));
    let modal_x = (viewport.x + (viewport.w - modal_w) * 0.5).round();
    let modal_y = (viewport.y + (viewport.h * 0.14).max(p.s(SPACE[7] + SPACE[4])))
        .min((viewport.bottom() - modal_h - p.s(SPACE[5])).max(viewport.y + p.s(SPACE[3])))
        .round();
    let modal = Rect::new(modal_x, modal_y, modal_w, modal_h);
    state.modal_rect = modal;
    let radius = p.s(radius_lg());
    p.surface(modal, &style, radius, viewport);

    // Search field.
    let input = Rect::new(modal.x, modal.y, modal.w, input_h);
    let pad_x = p.s(SPACE[5]);
    let icon_px = p.s(ICON_MD);
    // The mode, left of the field.
    let mode = p.styled(state.mode.label(), LABEL, None);
    let chip_h = p.s(LABEL.line() + SPACE[2] * 2.0);
    let chip = Rect::new(
        input.x + pad_x,
        input.y + ((input.h - chip_h) * 0.5).floor(),
        (mode.width + p.s(SPACE[3]) * 2.0).ceil(),
        chip_h,
    );
    p.rect(
        chip,
        rgba(t.accent_soft, 1.0),
        None,
        p.s(radius_md()),
        input,
    );
    let accent = rgba(t.accent, 1.0);
    p.emit_centered_y(&mode, chip.x + p.s(SPACE[3]), chip.y, chip.h, accent, input);
    let text_x = chip.right() + p.s(SPACE[4]);
    let text_w = (input.right() - pad_x - text_x).max(8.0);
    let query_style = TypeStyle {
        size: TITLE.size,
        ..BODY
    };
    let (display, color) = if state.query.is_empty() {
        (state.mode.placeholder().to_owned(), rgba(t.text_muted, 1.0))
    } else {
        (format!("{}|", state.query), p.fg(1.0))
    };
    let shaped = p.styled(&display, query_style, Some(text_w));
    p.emit_centered_y(&shaped, text_x, input.y, input.h, color, input);
    p.rect(
        Rect::new(
            modal.x + line,
            input.bottom(),
            (modal.w - line * 2.0).max(0.0),
            line,
        ),
        rgba(t.border, 1.0),
        None,
        0.0,
        modal,
    );

    // Direct buttons.
    let row_y = input.bottom() + line + p.s(SPACE[3]);
    let mut x = modal.x + pad_x;
    for (i, button) in PaletteButton::ALL.into_iter().enumerate() {
        let rect = widgets::button(
            &mut p,
            ui_state,
            hits,
            x,
            row_y,
            button.title(),
            None,
            ButtonKind::Secondary,
            WidgetId::PaletteButton(i),
            modal,
        );
        if state.button == Some(i) {
            let ring = rgba(t.accent, 1.0);
            p.rect(rect, [0.0; 4], Some(ring), p.s(radius_md()), modal);
        }
        x = rect.right() + p.s(SPACE[2]);
    }
    p.rect(
        Rect::new(
            modal.x + line,
            input.bottom() + line + buttons_h,
            (modal.w - line * 2.0).max(0.0),
            line,
        ),
        rgba(t.border, 1.0),
        None,
        0.0,
        modal,
    );

    // Results.
    let list_y = input.bottom() + line + buttons_h + line;
    let list_bottom = modal.bottom() - footer_h;
    let list_rect = Rect::new(modal.x, list_y, modal.w, (list_bottom - list_y).max(0.0));
    if let Some(footer) = footer {
        let rule = Rect::new(
            modal.x + line,
            list_bottom,
            (modal.w - line * 2.0).max(0.0),
            line,
        );
        p.rect(rule, rgba(t.border, 1.0), None, 0.0, modal);
        let text = p.styled(&footer, CAPTION, Some(modal.w - pad_x * 2.0));
        let muted = rgba(t.text_muted, 1.0);
        let h = footer_h - line;
        p.emit_centered_y(&text, modal.x + pad_x, list_bottom + line, h, muted, modal);
    }
    state.list_rect = list_rect;
    if empty {
        if let PaletteMode::Create { folder } = state.mode {
            // The project's root as fixed text, and why a path was refused.
            let root = state.root.as_deref().map(|r| r.display().to_string());
            let title = if folder { "New folder" } else { "New file" };
            let title = match &root {
                Some(root) => format!("{title} in {root}"),
                None => "No project folder".to_owned(),
            };
            let hint = state.error.as_deref().unwrap_or(
                "Enter creates it, with the folders it needs. A path ending in / is a folder.",
            );
            let icon = if folder { Icon::Folder } else { Icon::FileCode };
            widgets::empty_state(&mut p, list_rect, icon, &title, hint);
        } else {
            let (title, hint) = state.empty_text();
            widgets::empty_state(&mut p, list_rect, Icon::Search, title, hint);
        }
        return;
    }

    let max_scroll = state.filtered.len().saturating_sub(MAX_VISIBLE_ROWS);
    state.scroll = state.scroll.min(max_scroll);
    let item_pad = p.s(SPACE[2]);
    for (vis_i, &entry_idx) in state
        .filtered
        .iter()
        .enumerate()
        .skip(state.scroll)
        .take(MAX_VISIBLE_ROWS)
    {
        let Some(entry) = state.entries.get(entry_idx) else {
            continue;
        };
        let row_y = list_rect.y + list_pad + (vis_i - state.scroll) as f32 * row_h;
        if row_y + row_h > list_rect.bottom() + 1.0 {
            break;
        }
        let row = Rect::new(
            list_rect.x + item_pad,
            row_y,
            (list_rect.w - item_pad * 2.0).max(0.0),
            row_h,
        );
        if entry.kind == PaletteKind::Header {
            let title = p.styled(&entry.title, LABEL, None);
            let muted = rgba(t.text_muted, 1.0);
            p.emit_centered_y(
                &title,
                row.x + p.s(SPACE[3]),
                row.y,
                row.h,
                muted,
                list_rect,
            );
            continue;
        }
        let id = WidgetId::PaletteItem(vis_i);
        let selected = vis_i == state.selected && state.button.is_none();
        widgets::list_row(&mut p, ui_state, hits, row, selected, Some(id), list_rect);

        let inner_x = row.x + p.s(SPACE[3]);
        let mut right = row.right() - p.s(SPACE[3]);
        let icon_sm = p.s(ICON_SM);
        let icon_color = if selected {
            rgba(t.accent, 1.0)
        } else {
            rgba(t.text_muted, 1.0)
        };
        p.icon(
            entry.icon,
            Rect::new(inner_x, row.y, icon_px, row.h),
            icon_sm.max(icon_px),
            icon_color,
            row,
        );

        // Shortcut keycaps on the right.
        if let Some(shortcut) = &entry.shortcut {
            let cap_h = p.s(CAPTION.line() + SPACE[1] * 2.0);
            let cap_y = row.y + ((row.h - cap_h) * 0.5).floor();
            // Measure, then draw right-aligned.
            let w = widgets::keycaps_width(&mut p, shortcut);
            right -= w;
            widgets::keycaps(&mut p, right, cap_y, shortcut, row);
            right -= p.s(SPACE[3]);
        }

        // Category (muted CAPTION), then the title.
        let mut x = inner_x + icon_px + p.s(SPACE[3]);
        if !entry.category.is_empty() {
            let cat = p.styled(entry.category, CAPTION, None);
            p.emit_centered_y(&cat, x, row.y, row.h, rgba(t.text_muted, 1.0), row);
            x += cat.width.ceil() + p.s(SPACE[3]);
        }
        let title_w = (right - x).max(0.0);
        if title_w > 4.0 {
            let title = p.styled(&entry.title, BODY, Some(title_w));
            let fg = p.fg(1.0);
            p.emit_centered_y(
                &title,
                x,
                row.y,
                row.h,
                fg,
                Rect::new(x, row.y, title_w, row.h),
            );
            if let Some(detail) = &entry.detail {
                let x = x + title.width.ceil() + p.s(SPACE[3]);
                let detail_w = right - x;
                if detail_w > p.s(SPACE[6]) {
                    let detail = p.styled(detail, CAPTION, Some(detail_w));
                    let muted = rgba(t.text_muted, 1.0);
                    let clip = Rect::new(x, row.y, detail_w, row.h);
                    p.emit_centered_y(&detail, x, row.y, row.h, muted, clip);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_score_empty_query_matches_everything() {
        assert_eq!(fuzzy_score("", "New Tab"), Some(0));
        assert_eq!(fuzzy_score("   ", "Toggle Sidebar"), Some(0));
    }

    #[test]
    fn fuzzy_score_ranks_prefix_and_word_boundaries_higher() {
        let exact = fuzzy_score("new", "New Tab").expect("prefix match");
        let mid = fuzzy_score("new", "Open New Tab").expect("word match");
        let scattered = fuzzy_score("new", "N_e_w_something_long").expect("scattered match");
        assert!(exact > mid, "exact={exact}, mid={mid}");
        assert!(mid > scattered, "mid={mid}, scattered={scattered}");

        let boundary = fuzzy_score("nt", "New Tab").expect("boundary");
        let inside = fuzzy_score("nt", "Current").expect("inside");
        assert!(boundary > inside, "boundary={boundary}, inside={inside}");
    }

    #[test]
    fn fuzzy_score_rejects_non_subsequences_and_is_case_insensitive() {
        assert_eq!(fuzzy_score("xyz", "New Tab"), None);
        assert_eq!(fuzzy_score("bat", "Tab"), None);
        assert!(fuzzy_score("TOGGLE", "toggle sidebar").is_some());
    }

    #[test]
    fn palette_filters_and_navigates() {
        let entries = vec![
            PaletteEntry {
                kind: PaletteKind::Action(Action::NewTab),
                category: "Action",
                title: "New Tab".to_owned(),
                detail: None,
                shortcut: Some("Ctrl+Shift+T".to_owned()),
                icon: Icon::Plus,
            },
            PaletteEntry {
                kind: PaletteKind::Theme("Tokyo Night".to_owned()),
                category: "Theme",
                title: "Tokyo Night".to_owned(),
                detail: None,
                shortcut: None,
                icon: Icon::Settings,
            },
            PaletteEntry {
                kind: PaletteKind::Profile("PowerShell".to_owned()),
                category: "Profile",
                title: "PowerShell".to_owned(),
                detail: None,
                shortcut: None,
                icon: Icon::SquareTerminal,
            },
        ];
        let mut p = PaletteState::new(PaletteMode::Actions, entries);
        assert_eq!(p.filtered.len(), 3);
        p.move_down();
        assert_eq!(p.selected, 1);
        p.move_up();
        assert_eq!(p.selected, 0);
        p.move_up();
        assert_eq!(p.selected, 2);

        p.query = "tokyo".to_owned();
        p.refilter();
        assert_eq!(p.filtered.len(), 1);
        assert_eq!(
            p.selected_entry().map(|e| &e.kind),
            Some(&PaletteKind::Theme("Tokyo Night".to_owned()))
        );
    }

    #[test]
    fn tab_and_arrows_reach_every_button() {
        let mut p = PaletteState::new(PaletteMode::Actions, Vec::new());
        assert!(!p.move_button(true), "the arrows stay in the field");
        let mut seen = Vec::new();
        for _ in 0..PaletteButton::ALL.len() {
            p.cycle_focus(false);
            seen.push(p.button);
        }
        assert_eq!(seen, [Some(0), Some(1), Some(2), Some(3), Some(4)]);
        p.cycle_focus(false);
        assert_eq!(p.button, None);
        p.cycle_focus(true);
        assert_eq!(p.button, Some(4));
        assert!(p.move_button(true));
        assert_eq!(p.button, Some(0));
        p.switch(PaletteMode::Run, Vec::new());
        assert_eq!((p.button, p.opened), (None, PaletteMode::Actions));
    }

    #[test]
    fn prefixes_pick_a_mode() {
        assert_eq!(PaletteMode::from_prefix(">"), Some(PaletteMode::Actions));
        assert_eq!(PaletteMode::from_prefix("!"), Some(PaletteMode::Run));
        assert_eq!(PaletteMode::from_prefix("a"), None);
    }

    #[test]
    fn groups_show_only_with_an_empty_field_and_titles_are_skipped() {
        let base = vec![command_entry("base")];
        let mut p = PaletteState::new(PaletteMode::Actions, base);
        p.set_recents(
            vec![header_entry("Recent Commands"), command_entry("ls")],
            Vec::new(),
        );
        assert_eq!(p.filtered.len(), 3);
        assert_eq!(p.selected, 1);
        p.move_up();
        assert_eq!(p.selected, 2);
        p.move_down();
        assert_eq!(p.selected, 1);
        p.query = "s".to_owned();
        p.refilter();
        let titles: Vec<&str> = p
            .filtered
            .iter()
            .map(|&i| p.entries[i].title.as_str())
            .collect();
        assert_eq!(titles, ["base"]);
    }

    #[test]
    fn run_mode_lists_the_typed_text_first() {
        let mut p = PaletteState::new(PaletteMode::Run, Vec::new());
        p.commands = vec!["pnpm dev".to_owned(), "pnpm".to_owned(), "ls".to_owned()];
        p.query = "pnpm".to_owned();
        p.refilter();
        let titles: Vec<&str> = p.entries.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, ["Run `pnpm`", "pnpm dev"]);
        assert_eq!(p.entries[0].kind, PaletteKind::Run("pnpm".to_owned()));
    }

    #[test]
    fn long_commands_wrap_without_losing_text() {
        assert_eq!(wrap_chars("abcde", 2), ["ab", "cd", "e"]);
        assert_eq!(wrap_chars("añ", 0), ["a", "ñ"]);
    }

    #[test]
    fn late_entries_keep_the_selection() {
        let entry = |title: &str| PaletteEntry {
            kind: PaletteKind::Theme(title.to_owned()),
            category: "Theme",
            title: title.to_owned(),
            detail: None,
            shortcut: None,
            icon: Icon::Settings,
        };
        let mut p = PaletteState::new(PaletteMode::Actions, vec![entry("Nord"), entry("Paper")]);
        p.move_down();
        p.extend(vec![entry("Mine")]);
        assert_eq!(p.selected_entry().map(|e| e.title.as_str()), Some("Paper"));
        assert!(p.has_theme("mine"));
        assert_eq!(p.filtered.len(), 3);
    }

    #[test]
    fn two_step_confirmation_and_cancel() {
        let entry = |title: &str| PaletteEntry {
            kind: PaletteKind::Theme(title.to_owned()),
            category: "Action",
            title: title.to_owned(),
            detail: None,
            shortcut: None,
            icon: Icon::Terminal,
        };
        let mut p = PaletteState::new(
            PaletteMode::Actions,
            vec![entry("Clear history"), entry("Other")],
        );
        assert!(!p.confirming_selected());
        p.ask_confirm("Confirm: clear 3 entries?".to_owned());
        assert!(p.confirming_selected());
        assert_eq!(
            p.selected_entry().map(|e| e.title.as_str()),
            Some("Confirm: clear 3 entries?")
        );
        // Moving the selection cancels and restores the title.
        p.move_down();
        p.move_up();
        assert!(!p.confirming_selected());
        assert_eq!(
            p.selected_entry().map(|e| e.title.as_str()),
            Some("Clear history")
        );
        // Typing cancels too.
        p.ask_confirm("Confirm?".to_owned());
        p.query.push('c');
        p.refilter();
        assert!(!p.confirming_selected());
        assert!(p.entries.iter().all(|e| !e.title.starts_with("Confirm")));
    }
}
