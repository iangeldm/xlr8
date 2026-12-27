//! Application state and winit event handling.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{KeyEvent, Modifiers, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::{Key, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::{CursorIcon, Window, WindowId};

use crate::app_state::AppState;
use crate::bench::{self};
use crate::key_select::KeySelection;
use alacritty_terminal::term::TermMode;

use crate::bindings::{self, Action, Platform};
use crate::blocks::{BlockId, InputMode, compute_input_mode};
use crate::clipboard::{ClipboardKind, ClipboardWorker, PasteTarget};
use crate::config::theme;
use crate::config::{ConfigWarning, LayoutMode, Settings};
use crate::editor::highlight::CommandIndex;
use crate::editor::{format_for_pty, guard_after_resize};
use crate::event::{TabId, UserEvent};
use crate::extensions::{ExtensionId, ExtensionSet, memory, migrate};
use crate::git::{ActionRefresh, GitWorker, RefreshScope};
use crate::history::stats::{ActiveTimer, Stats};
use crate::history::store::{HistoryStore, StoreEvent};
use crate::history::{FinishedCommand, History, unix_secs};
use crate::input::Mods;
use crate::links::Link;
use crate::pointer::PointerState;
use crate::renderer::ViewportInsets;
use crate::renderer::{FontParams, Renderer};
use crate::scm::ScmWorker;
use crate::scm::optimistic::Optimistic;
use crate::scroll::WheelAccel;
use crate::session::{Launch, TermSession, TermSize};
use crate::shell::detect::RealSystem;
use crate::shell::integration::{build_command, new_nonce};
use crate::shell::profiles::{Profile, detect_all, merge, resolve_startup};
use crate::suggest::SuggestionEngine;
use crate::tabs::{Tab, TabManager};
use crate::ui::anim::{self, AnimKey, MotionKind};
#[cfg(windows)]
use crate::ui::chrome;
use crate::ui::completion_popup::CompletionPopup;
use crate::ui::history_search::HistorySearchState;
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::motion::OverlayMotion;
use crate::ui::palette::{
    FilesCommand, PaletteButton, PaletteEntry, PaletteKind, PaletteMode, PaletteState,
};
use crate::ui::primitives::UiDrawList;
use crate::ui::profile_menu::ProfileMenuState;
use crate::ui::scrollbars::Scrollbars;
use crate::ui::settings::SettingsState;
use crate::ui::settings::fields::SettingsPage;
use crate::ui::settings::worker::SettingsJob;
use crate::ui::settings::worker::SettingsWorker;
use crate::ui::sidebar::{SidebarSection, SidebarState};
use crate::ui::state::{UiState, WidgetId};
use crate::ui::surface::{Dirty, Reuse, Surface};

use self::frame_ui::FrameKey;

mod actions;
mod ai_ui;
mod api_ui;
mod app_menu;
mod bench_api_ui;
mod bench_extensions_ui;
mod bench_remote_ui;
mod bench_run;
mod bench_ssh_ui;
mod bench_typing;
mod frame_chrome_ui;
mod frame_panes_ui;
mod frame_ui;
mod keys_ui;
mod pointer_ui;
mod settings_text_ui;
mod settings_ui;
#[cfg(feature = "sql")]
mod sql_ui;
mod user_events;
mod window_ui;
pub use api_ui::PaletteApi;
#[cfg(feature = "sql")]
pub use sql_ui::PaletteSql;
mod bench_files;
mod bench_interact;
mod bench_perf;
mod bench_project_ui;
mod bench_scm;
#[cfg(feature = "sql")]
mod bench_sql_ui;
mod bench_workspace_ui;
mod browser_ui;
mod detach_ui;
mod diff_ui;
mod extensions_ui;
pub use extensions_ui::ExtensionsEvent;
mod files_ui;
mod float_ui;
mod lsp_ui;
mod media_ui;
mod mosaic_ui;
mod notify_ui;
mod palette_ui;
mod ports_ui;
mod project_alerts;
mod project_env;
mod project_ports;
mod project_ui;
mod remote_ui;
mod task_ui;
pub use remote_ui::RemoteEvent;
#[cfg(test)]
mod scm_tests;
mod scm_ui;
mod search_ui;
mod session_ui;
mod shutdown_ui;
mod ssh_ui;
mod tabs_ui;
#[cfg(test)]
mod test_app;
mod tools_ui;
mod update_ui;
mod utility_ui;
mod viewer_ui;
use crate::ui::stats::StatsPanelState;
use crate::ui::statusbar;
use crate::ui::text::TextCache;
use crate::ui::toast::{ToastKind, ToastManager};
use crate::ui::topbar::TabBarLayout;
use crate::ui::welcome::WelcomeState;
pub use bench_run::BenchRun;
use bench_run::TYPING_EDITOR_TIMEOUT;
use bench_run::TYPING_KEY_GAP;
use bench_run::TypingPhase;
use bench_run::TypingRun;
use frame_ui::refresh_interval;
use keys_ui::SearchStep;
use keys_ui::search_bar;
use pointer_ui::open_link;
use settings_ui::apply_ui_globals;

const APP_NAME: &str = "xlr8";
const DEFAULT_SIZE: LogicalSize<u32> = LogicalSize::new(1024, 640);

/// Refresh rate assumed when the monitor does not report one.
const DEFAULT_REFRESH_MILLIHERTZ: u32 = 60_000;

pub struct App {
    /// The optional features that are on (SPEC 42).
    extensions: ExtensionSet,
    /// What is left to do about them after an update.
    extensions_step: migrate::Step,
    /// The ones that were turned off outside the view with work open: they
    /// turn off when it ends.
    extensions_ending: ExtensionSet,
    /// The ones that are closing what they have open, and which of those
    /// `config.json` must hear about.
    extensions_stopping: ExtensionSet,
    extensions_unsaved: ExtensionSet,
    extensions_usage: extensions_ui::UsageWatch,
    /// Windows to close once the terminal that takes their place is there.
    closes_after_spawn: Option<(TabId, Vec<TabId>)>,
    /// The last time the view turned each one on or off: `config.json` may
    /// still have what was there before.
    extensions_set_at: [Option<Instant>; ExtensionId::COUNT],
    /// What `config.json` said the last time it was read.
    extensions_in_file: ExtensionSet,
    /// Where `config.json` is; `None` without a config directory.
    paths: Option<crate::config::paths::Paths>,
    /// The API client (SPEC 28): `None` until its tab or a window opens.
    api: Option<Box<crate::api::ApiState>>,
    /// The SQL client (SPEC 37): nothing until something of it opens.
    #[cfg(feature = "sql")]
    sql: sql_ui::SqlUi,
    /// Where the client's menus open: the last press.
    api_menu_anchor: [f32; 2],
    /// The environments dialog under its auth menu.
    api_dialog_behind: Option<Box<api_ui::ApiDialog>>,
    /// A shortcut pressed while the API tree had the keyboard.
    api_pending_action: Option<Action>,
    /// A palette command waiting for the projects.
    api_pending_palette: Option<api_ui::PaletteApi>,
    /// The `project-io` thread of the quick search and the Project tab
    /// (SPEC 32). Not running until a job is submitted.
    project_io: crate::api::io::IoHandle,
    /// The alerts of the focused project and the thread that checks them.
    alerts: project_alerts::AlertsState,
    alerts_io: crate::api::io::IoHandle,
    /// The `search-io` thread (SPEC 35), only while a search runs.
    search_io: crate::api::io::IoHandle,
    search_generation: u64,
    /// The Project tab's state; `None` while the tab is not on screen.
    project: Option<Box<crate::project::ProjectState>>,
    project_generation: u64,
    /// The `.env` keys of the API client's `{{env.X}}` (SPEC 32).
    api_env: api_ui::ApiEnv,
    /// The last value of each variable of a saved command, this session.
    command_values: std::collections::HashMap<(String, String), String>,
    /// Tasks whose terminal is still starting.
    pending_tasks: std::collections::HashMap<TabId, crate::project::run::TaskRun>,
    /// Counts the quick search's index walks.
    quick_generation: u64,
    /// Terminals by focus, the last first: its project is searched while a
    /// file window has the focus.
    terminal_mru: Vec<TabId>,
    /// The quick search's creation in `fs-worker`: request and path.
    quick_create: Option<(u64, PathBuf)>,
    /// The window whose field or body asked for the clipboard.
    api_paste_tab: Option<TabId>,
    /// The highlight and lint workers started after the client did.
    api_owns_highlighter: bool,
    api_owns_linter: bool,
    /// The request whose «waiting for the keyring» hint was drawn.
    api_keyring_hinted: Option<Instant>,
    /// Remote (SPEC 29): `None` while it is off.
    remote: Option<Box<remote_ui::RemoteState>>,
    /// The access was closed because its extension was just turned on, and
    /// `config.json` may still say that it is open.
    remote_kept_closed: bool,
    /// The newer release, if the check found one (v1.7.1).
    update: update_ui::UpdateState,
    /// Numbers each start, to drop the events of an older one.
    remote_generation: u64,
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    tabs: TabManager,
    proxy: EventLoopProxy<UserEvent>,
    modifiers: Modifiers,
    wheel: WheelAccel,
    pointer: PointerState,
    clipboard: ClipboardWorker,
    /// What the keyboard talks to instead of the PTY, if anything.
    prompt: Prompt,
    /// Link under the pointer while Ctrl/Cmd is held.
    hover_link: Option<Link>,
    /// UI interaction state (hit-testing, hover, tooltips, animations).
    ui_state: UiState,
    /// Cached shaped UI text runs.
    text_cache: TextCache,
    /// Active toast notifications.
    toasts: ToastManager,
    /// Reusable UI draw list for the current frame.
    ui_draw: UiDrawList,
    /// User home directory cached at startup for `~` abbreviation.
    home_dir: Option<PathBuf>,
    /// Background git status worker.
    git_worker: GitWorker,
    /// Source Control write operations, one at a time (SPEC 17).
    scm_worker: ScmWorker,
    /// Operations sent to `ScmWorker` and not answered yet.
    scm_pending: Vec<scm_ui::PendingScm>,
    /// Where `changes` comes from: what git said and what is on its way.
    scm_model: Option<Optimistic>,
    /// Dragging the Graph section's top edge: start y and height.
    scm_graph_drag: Option<(f32, f32)>,
    /// The automatic fetch's clock (SPEC 17).
    auto_fetch: crate::scm::autofetch::AutoFetch,
    /// What the remote picker was opened for.
    scm_remote_need: Option<scm_ui::RemoteNeed>,
    /// The command the next spawned terminal runs («Run in Terminal»).
    next_spawn_command: Option<String>,
    /// Commands waiting for their spawned terminal.
    spawn_commands: std::collections::HashMap<TabId, String>,
    /// Latest git query generation accepted by the UI thread.
    git_generation: u64,
    /// Whether the pointer is currently over chrome (bars/toasts), so leaving
    /// it restores the terminal cursor.
    pointer_over_chrome: bool,
    /// Current window title.
    title: String,
    /// Minimum time between two frames: one monitor refresh interval.
    frame_interval: Duration,
    /// Start of the last frame, for pacing.
    last_frame: Option<Instant>,
    /// Deferred redraw: fires in `about_to_wait` once this instant passes.
    redraw_at: Option<Instant>,
    /// `Some` in `xlr8 --bench`.
    bench: Option<BenchRun>,
    /// Applied settings: config.json and the active theme.
    settings: Settings,
    /// In-memory layout state (initialized from `config.json`, updated on hot-reload).
    layout_mode: LayoutMode,
    /// The side panels: Sessions, Files and Changes, each at the left or
    /// the right, open or closed, with its width (v0.16.0).
    dock: crate::ui::dock::DockLayout,
    /// The tools panel still docks where `layout.panels` says (SPEC 27):
    /// no saved layout and not moved by hand.
    tools_side_from_config: bool,
    /// Where each side panel was drawn last frame.
    panel_rects: Vec<(SidebarSection, Rect)>,
    /// Horizontal tab bar scroll/hit layout.
    tab_bar: TabBarLayout,
    /// Left sidebar sections, scroll and hit layout.
    sidebar: SidebarState,
    /// `fs-worker` (SPEC 13), started the first time a folder is listed.
    files_worker: Option<crate::files::worker::FsWorker>,
    /// Generation of the file tree; bumps with every new root.
    files_generation: u64,
    /// Monotonic id for Files CRUD requests sent to `fs-worker` (SPEC 18).
    files_op_seq: u64,
    /// In-flight move-to-trash requests (`id -> (path, is_dir)`) for
    /// permanent-delete fallback if the OS trash is unavailable.
    files_pending_deletes: std::collections::HashMap<u64, (PathBuf, bool)>,
    /// `fs-watch` (SPEC 13), started the first time a folder is watched.
    files_watcher: Option<crate::files::watch::DirWatcher>,
    /// `notify` could not start: the tree refreshes on the git triggers.
    files_watch_failed: bool,
    /// The folders `fs-watch` was last told to watch.
    files_watched: Vec<PathBuf>,
    /// Last frame asked for by index progress (at most one per 100 ms).
    index_redraw_at: Option<Instant>,
    /// External editors (SPEC 13), detected once per session (or on
    /// «Rescan»); `None` until the first detection ends.
    editors: Option<Vec<crate::files::editors::DetectedEditor>>,
    editors_scanning: bool,
    /// An «open in editor» waiting for the detection.
    pending_editor_open: Option<files_ui::EditorRequest>,
    /// Last `ReadFile` request id of the viewer (SPEC 13).
    viewer_request: u64,
    /// Spawned when the first media file opens (SPEC 23).
    media_worker: Option<crate::media::worker::MediaWorker>,
    markdown_worker: Option<crate::markdown::worker::MarkdownWorker>,
    md_fetcher: Option<crate::markdown::fetch::RemoteImageFetcher>,
    mermaid_worker: Option<crate::markdown::mermaid::MermaidWorker>,
    /// The details panel of images and PDF: closed until asked for, then
    /// open for every one, until closed again. Not saved.
    media_details: bool,
    /// The texture and request of every media view, to free what closes.
    media_shown: std::collections::HashMap<crate::media::ImageId, crate::files::document::DocId>,
    /// A selection drag in the viewer is in progress.
    viewer_dragging: bool,
    /// The selection's pointer rests past an edge of the code: when to scroll
    /// again, and where it is (v1.10.0).
    viewer_autoscroll: Option<(Instant, [f32; 2])>,
    scm_message_dragging: bool,
    scm_message_last_click: Option<(Instant, [f32; 2], u8)>,
    /// `highlight-worker`, started with the first file opened.
    highlight_worker: Option<crate::files::highlight::HighlightWorker>,
    /// `lint-worker`, started lazily on the first lint or format request (SPEC 19).
    lint_worker: Option<crate::lint::worker::LintWorker>,
    /// In-memory per-language snippets index, rebuilt only on config reload (SPEC 26).
    snippet_index: crate::files::snippets::SnippetIndex,
    /// Lazy single-threaded LSP lifecycle manager (`None` until first compatible file, SPEC 26).
    lsp_manager: Option<crate::lsp::manager::LspManager>,
    /// Active server states keyed by `(language, root)` (SPEC 26).
    lsp_statuses: std::collections::HashMap<
        crate::lsp::protocol::ServerKey,
        (String, crate::lsp::protocol::ServerState),
    >,
    /// Installs running or without their tool, by extension id (SPEC 40).
    lsp_installs: std::collections::HashMap<&'static str, crate::lsp::strip::InstallState>,
    /// The tools of the Extensions view (SPEC 42).
    tools: crate::ui::extensions::Tools,
    /// Languages whose missing server strip was dismissed (SPEC 40).
    lsp_dismissed: std::collections::HashSet<crate::lsp::protocol::LspLanguage>,
    /// Monotonic counter for LSP interactive requests (completion, hover, def, sig, codeAction).
    lsp_next_request_id: u64,
    /// In-memory navigation stack for Go-to-Definition (`F12` / `Alt+←`, SPEC 26).
    lsp_nav_stack: crate::lsp::nav::NavStack,
    /// Pending cursor jump `(path, line, utf16_col)` once an opened definition file finishes loading.
    lsp_pending_jump: Option<(PathBuf, usize, u32)>,
    /// A match of the project search to select once its file loads: path,
    /// 1-based line, byte column and length (SPEC 35).
    search_pending_select: Option<(PathBuf, usize, usize, usize)>,
    /// Debounced pointer hover request `(deadline, path, line, byte_col)` (SPEC 26).
    lsp_hover_due: Option<(Instant, PathBuf, usize, usize)>,
    /// The color under the pointer and when its palette opens (SPEC 40).
    color_due: Option<(Instant, usize, crate::files::colors::ColorSpan)>,
    /// `diff-worker`, started with the first diff opened.
    diff_worker: Option<crate::files::diff::DiffWorker>,
    /// The diff layout picked with `Alt+V` or the button, for this run of
    /// the app (not saved).
    diff_layout_choice: Option<crate::ui::viewer::DiffLayout>,
    /// «Go to repo root»: (tab folder it was chosen in, root shown).
    files_root_override: Option<(PathBuf, PathBuf)>,
    /// Changes of the repo the file tree is in (SPEC 13); `None` outside a
    /// repository or before the first answer.
    changes: Option<crate::git::RepoChanges>,
    /// Generation of the last `ChangesUpdated` applied.
    changes_generation: u64,
    /// Generation of the last read of the changes that no action of the panel
    /// asked for: any file may be another.
    outside_read: std::cell::Cell<u64>,
    /// The reads after actions of the panel, and what each one touched.
    action_reads: Vec<ActionRead>,
    /// git answered for the current tree root (`changes: None` then means
    /// «not a repository»).
    changes_answered: bool,
    /// Branch, upstream, operation… of the same repo as `changes` (SPEC 17).
    repo_info: Option<crate::git::RepoInfo>,
    /// The side panel whose inner edge is being dragged: its section, the
    /// pointer x and its width (logical) at the press.
    panel_resizing: Option<(SidebarSection, f32, f32)>,
    /// Deferred PTY resize once the sidebar animation or drag finishes.
    sidebar_resize_pending: bool,
    /// Active horizontal tab drag-to-reorder state.
    tab_drag: Option<TabDrag>,
    /// Active vertical sidebar tab drag-to-reorder state.
    sidebar_tab_drag: Option<SidebarTabDrag>,
    /// Last left-click on a tab, for double-click inline rename.
    last_tab_click: Option<(Instant, TabId)>,
    /// Profiles found on the system (WSL included), filled by the
    /// `profile-detect` thread; `None` until it finishes. Merged with the
    /// config on use (`merged_profiles`).
    profiles: Arc<Mutex<Option<Vec<Profile>>>>,
    /// `--profile <name>`.
    requested_profile: Option<String>,
    /// Where the shell integration scripts are written; `None` runs every
    /// shell in classic mode.
    data_dir: Option<PathBuf>,
    /// User themes directory (`themes/*.json`), for live theme switching from
    /// the command palette.
    /// Bundled and user code themes, once `settings-worker` read them.
    code_themes: Vec<crate::config::code_theme::CodeTheme>,
    /// What the editor and the diffs paint with (SPEC 22).
    code_colors: crate::config::code_theme::ResolvedCodeTheme,
    themes_dir: Option<PathBuf>,
    /// Async `PATH` executable index for input editor syntax highlighting.
    command_index: CommandIndex,
    /// Suggestions (SPEC 09): owns the UI thread's persistent history.
    suggest: SuggestionEngine,
    /// Cached static tooltips for the top-bar navigation buttons, invalidated
    /// only when `config.keybindings` changes (SPEC 20).
    nav_tooltips: NavTooltips,
    /// Open `Tab` completion popup (SPEC 09).
    completion: Option<CompletionPopup>,
    /// A `Tab` press that missed `SuggestCache` and is waiting for `suggest-worker`.
    pending_tab: Option<PendingTab>,
    /// Input editor area of the last frame (anchor of the `Ctrl+R` search).
    editor_area: Rect,
    /// True while dragging a mouse selection inside the built-in input editor.
    editor_dragging: bool,
    /// Last click in the input editor for double/triple click selection.
    editor_last_click: Option<(Instant, (usize, usize), u8)>,
    /// Brief visual check feedback on a block copy button.
    copied_feedback: Option<(WidgetId, Instant)>,
    /// Process start to the first `present` (`--bench` report).
    first_frame: Option<Duration>,
    /// Block under the pointer (its floating actions show).
    hovered_block: Option<BlockId>,
    /// The window has the keyboard focus.
    window_focused: bool,
    /// Entrance and exit of the top overlay (SPEC 12).
    overlay_motion: OverlayMotion,
    /// Session zoom of the terminal font, in points (`Ctrl+=` / `Ctrl+-`).
    font_zoom: f32,
    /// AI usage read from the agents' logs (SPEC 12), once read.
    ai_stats: Option<crate::history::ai_usage::AiStats>,
    ai_scanning: bool,
    /// The shared scrollbars of the frame (SPEC 12).
    scrollbars: Scrollbars,
    /// Tab and display offset of the last frame's grid cursor (a smooth
    /// cursor jumps when the view scrolled).
    cursor_display: Option<(TabId, usize)>,
    /// `state.json` (SPEC 12) and where it lives (`None`: no data
    /// directory, or `--bench`).
    app_state: AppState,
    state_file: Option<PathBuf>,
    /// Custom decorations failed in this session (no compositor support for
    /// `drag_window`/`drag_resize_window`): native ones until restart.
    chrome_fallback: bool,
    /// Last press on the free title bar, for double click (custom
    /// decorations).
    last_titlebar_click: Option<Instant>,
    /// Snap layouts subclass of the window (Windows, custom decorations).
    #[cfg(windows)]
    snap: Option<Arc<chrome::win::SnapState>>,
    /// Usage statistics (SPEC 09); empty until `HistoryLoaded`.
    stats: Stats,
    /// Background writer of `history.json`/`stats.json` (mirror of
    /// `history` and `stats`); `None` without a data directory or in bench.
    history_store: Option<HistoryStore>,
    /// The saved session read at startup (SPEC 14), until the window and
    /// the tabs are restored from it.
    restored_session: Option<Box<crate::restore::model::SessionFile>>,
    /// Warning about the saved session to show once the window is up.
    restore_notice: Option<String>,
    /// Restored tabs that start after the first frame.
    deferred_restore: Vec<session_ui::RestoreTab>,
    /// Restored tabs still spawning.
    pending_restore: std::collections::HashMap<TabId, session_ui::PendingRestore>,
    /// The arrangement of the groups in the saved session, put back when its
    /// terminals are in (SPEC 35).
    saved_mosaic: Vec<crate::restore::model::GroupLayoutSnapshot>,
    /// The windows side by side (v0.17.0).
    mosaic: crate::ui::mosaic::MosaicState,
    /// A window dragged by its header.
    pane_drag: Option<mosaic_ui::PaneDrag>,
    /// A gutter of the mosaic being dragged.
    gutter_drag: Option<crate::ui::mosaic::Gutter>,
    /// The gutter pressed last and when, to tell a double click.
    gutter_last_press: Option<(u16, Instant)>,
    pending_pane_resize: Option<mosaic_ui::PendingPaneResize>,
    /// The group a terminal being spawned joins.
    spawn_groups: std::collections::HashMap<TabId, u64>,
    /// The groups of windows, in the Sessions panel's order (v0.17.0).
    groups: Vec<mosaic_ui::GroupInfo>,
    /// Last group id given.
    next_group: u64,
    /// The group the next `spawn_tab` joins (else the active one).
    next_spawn_group: Option<u64>,
    /// The window each group had focused last.
    group_focus: std::collections::HashMap<u64, TabId>,
    /// The tab the tools panel shows (v0.17.0).
    tools_tab: crate::ui::sidebar::ToolsTab,
    /// Closed terminals, the last one last (v0.17.0).
    closed_tabs: Vec<tabs_ui::ClosedTab>,
    /// Where terminals being spawned go when ready.
    spawn_slots: std::collections::HashMap<TabId, tabs_ui::SpawnSlot>,
    /// Terminals to close at the next `about_to_wait` (from a menu).
    pending_closes: Vec<TabId>,
    /// Panes confirmed to close without further dirty-buffer prompts (SPEC 18).
    pending_force_closes: Vec<TabId>,
    /// Deferred window close triggered once dirty saves finish or are discarded.
    pending_window_close: bool,
    /// User chose «Don't Save» on window close; skip dirty-buffer re-prompt.
    discard_dirty_on_close: bool,
    /// Last click inside the code editor for double/triple-click selection.
    viewer_last_click: Option<(Instant, (usize, usize), u8)>,
    /// In-flight atomic `FsRequest::WriteFile` paths by request id.
    editor_saves: std::collections::HashMap<u64, PathBuf>,
    /// Recently saved file paths (to suppress self-triggered watcher reloads).
    editor_recent_saves: std::collections::HashMap<PathBuf, Instant>,
    /// Close action waiting for in-flight editor saves to succeed.
    editor_after_save: Option<viewer_ui::AfterSave>,
    /// The app's menu, if open (SPEC 40).
    app_menu: Option<crate::ui::context_menu::ContextMenu<app_menu::AppMenuAction>>,
    /// The terminal's selection the keys are extending (SPEC 40).
    key_selection: Option<KeySelection>,
    /// Expanded folders of the roots shown before, most recent first
    /// (SPEC 14): restored when their root shows again, and saved.
    expanded_roots: Vec<crate::restore::model::ExpandedDirs>,
    /// Remembered folders of the tree's root still waiting for their
    /// parent's listing.
    pending_expand: Vec<String>,
    /// The safe close (SPEC 14).
    shutdown: crate::shutdown::ShutdownState,
    /// `(tab, record id)` running when the close began: saved with the
    /// «interrupted when xlr8 closed» label if they end interrupted.
    closing_records: std::collections::HashSet<(TabId, u64)>,
    /// The `notify-worker` thread (SPEC 14), started with the first
    /// desktop notification.
    notify_worker: Option<crate::notifications::NotifyWorker>,
    notify_limit: crate::notifications::RateLimit,
    /// The `port-probe` thread (SPEC 14), started with the first probe.
    port_prober: Option<crate::ports::PortProber>,
    /// `browser.detect_ports` with an extension that uses them, shared with
    /// every reader's detection.
    ports_enabled: Arc<std::sync::atomic::AtomicBool>,
    /// Sessions of tabs closed while busy, being stopped (SPEC 14).
    background_close: crate::shutdown::BackgroundClose<TermSession>,
    /// SSH tabs being stopped because SSH turns off (SPEC 42).
    ssh_stopping: crate::shutdown::BackgroundClose<TabId>,
    /// Saved order of the restored tabs (to insert the late ones).
    restore_order: std::collections::HashMap<TabId, usize>,
    /// The `session-store` thread (SPEC 14); `None` when another instance
    /// owns the session, or with `--bench`.
    session_store: Option<crate::restore::store::SessionStore>,
    /// The saved session's metadata may have changed since it was sent.
    session_meta_dirty: bool,
    session_meta_sent_at: Option<Instant>,
    /// `settings-worker`: every settings-screen read/write of config.json
    /// and themes (SPEC 10). `None` without a config directory or in bench.
    settings_worker: Option<SettingsWorker>,
    /// OpenRouter requests (SPEC 17), started the first time they are
    /// needed.
    ai_worker: Option<crate::ai::worker::AiWorker>,
    /// Where the API key comes from (`None` until asked once).
    ai_key_status: Option<crate::ai::secret::KeyStatus>,
    ai_key_asked: bool,
    /// The message being generated: its repo and the box's text before.
    ai_generating: Option<ai_ui::Generating>,
    /// The settings screen (SPEC 10); `None` while closed (no cost).
    settings_ui: Option<SettingsState>,
    /// `HistoryLoaded` arrived; before that, recorded commands are also kept
    /// in `preload_records` and replayed over the loaded data.
    history_loaded: bool,
    preload_records: Vec<FinishedCommand>,
    /// Focused-time accounting for the statistics.
    active_timer: ActiveTimer,
    /// The built-in browser panel (SPEC 14).
    browser: crate::browser::BrowserPanel,
    /// Its native webview, created with the first page shown.
    web: Option<crate::browser::view::WebPane>,
    /// Pure-Rust local HTTP server for HTML Live Preview (SPEC 25).
    live_preview: Option<crate::browser::live_preview::LivePreviewServer>,
    /// What went to the system browser.
    #[cfg(test)]
    opened_outside: Vec<String>,
    /// Where the panel and its page were drawn last frame.
    browser_layout: crate::ui::browser_panel::BrowserLayout,
    /// The docked panel's left edge is being dragged.
    browser_resizing: bool,
    /// Logical width the docked browser takes from the terminal (0: none).
    dock_right_logical: f32,
    /// Next run of GTK's loop (Linux, while a webview exists).
    browser_pump_at: Option<Instant>,
    /// Files and Changes: in the sidebar or floating (SPEC 14).
    explorer_mode: crate::ui::float::PanelMode,
    /// The floating explorer's rectangle (logical) and whether it shows.
    explorer_float: Option<crate::ui::float::FloatRect>,
    explorer_float_open: bool,
    /// Where the floating explorer was drawn last frame (physical).
    explorer_float_rect: Rect,
    /// A floating panel being moved or resized.
    float_drag: Option<crate::ui::float::FloatDrag>,
    /// The floating panel drawn on top.
    float_front: crate::ui::float::PanelKind,
    /// Windows of their own (v0.19.0): a tab or the tools panel each.
    detached: Vec<detach_ui::Detached>,
    /// The detached window whose context is swapped in (`None`: the main
    /// window's).
    solo: Option<detach_ui::DetachKind>,
    /// The window the open prompt and completion popup belong to (`None`:
    /// the main one).
    prompt_ctx: Option<detach_ui::DetachKind>,
    /// Windows to detach or dock after the current event.
    pending_detach: Vec<detach_ui::DetachKind>,
    /// Bumped when the theme or the font changes: detached renderers catch
    /// up at their next use.
    render_gen: u64,
    /// The generation the main window's renderer has.
    main_render_gen: u64,
    /// Optional background thread sampling CPU / GPU / RAM for the status bar.
    usage_monitor: crate::usage::UsageMonitor,
    /// Latest resource usage snapshot (`None` when disabled or before first sample).
    app_usage: Option<crate::usage::AppUsage>,
    /// What the last frame drew and what the next one has to.
    reuse: Reuse<FrameKey>,
    /// Where the focused window was drawn, and the height of its editor.
    pane_place: (ViewportInsets, f32),
    /// The next frame is only for `app_usage`.
    usage_frame: bool,
}

/// Horizontal drag-to-reorder state for the top bar tab strip.
struct TabDrag {
    id: TabId,
    start_x: f32,
    active: bool,
    /// Pointer x minus the tab's left edge at the press.
    grab: f32,
    /// Last pointer x.
    x: f32,
}

/// Vertical drag-to-reorder state for the sidebar session list.
struct SidebarTabDrag {
    id: TabId,
    start_y: f32,
    active: bool,
    /// Pointer y minus the row's top at the press.
    grab: f32,
    /// Last pointer y.
    y: f32,
}

/// How long a copy button shows its check mark (SPEC 12).
const COPY_FEEDBACK: Duration = Duration::from_millis(1_200);
/// Bytes of the texts of a window whose memory is given back to the system
/// when it closes (SPEC 43).
const LARGE_TEXT: usize = 1024 * 1024;
/// Maximum time a pending `Tab` completion waits for `suggest-worker` before
/// being discarded (SPEC 20).
const PENDING_TAB_TIMEOUT: Duration = Duration::from_secs(2);

/// Cached static tooltip labels for the top-bar navigation buttons, rebuilt
/// only when `config.keybindings` changes.
struct NavTooltips {
    app_menu: String,
    extensions: String,
    sessions: String,
    scroll_bottom: String,
    project_search: String,
}

impl NavTooltips {
    fn build(keymap: &crate::bindings::Keymap) -> Self {
        let label =
            |action: Action, name: &str| match keymap.combo_label(action, Platform::current()) {
                Some(combo) => format!("{name} ({combo})"),
                None => name.to_owned(),
            };
        Self {
            app_menu: label(Action::AppMenu, "Menu"),
            extensions: label(Action::OpenExtensions, "Extensions"),
            sessions: label(Action::ToggleSidebar, "Sessions"),
            scroll_bottom: label(Action::ScrollBottom, "Scroll to bottom"),
            project_search: label(Action::FindInProject, "Search in project"),
        }
    }
}

/// A `Tab` press that missed `SuggestCache` and is waiting for `suggest-worker`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingTab {
    tab_id: TabId,
    text: String,
    cursor_byte: usize,
    requested_at: Instant,
}

/// The animations before the first frame: nothing slides in.
fn starting_ui_state(config: &crate::config::Config, sessions_open: bool) -> UiState {
    let mut ui_state = UiState::new();
    ui_state.anims.set_mode(config.ui.animations);
    let now = Instant::now();
    let initial_tabs_visible = config.layout.mode == LayoutMode::Tabs
        || (config.layout.mode == LayoutMode::Both && !sessions_open);
    ui_state.anims.set_immediate(
        AnimKey::TabBarOpacity,
        if initial_tabs_visible { 1.0 } else { 0.0 },
        now,
    );
    // The panels' widths are set at the first frame (they need the
    // window's width).
    ui_state
        .anims
        .set_immediate(AnimKey::SidebarWidth, 0.0, now);
    ui_state
        .anims
        .set_immediate(AnimKey::DockRightWidth, 0.0, now);
    ui_state
}

/// The side panels, the browser and the explorer a window starts with.
struct StartPanels {
    dock: crate::ui::dock::DockLayout,
    browser: crate::browser::BrowserPanel,
    explorer: (
        crate::ui::float::PanelMode,
        Option<crate::ui::float::FloatRect>,
        bool,
    ),
    tools_tab: crate::ui::sidebar::ToolsTab,
    /// Without a saved layout the panels dock where `layout.panels` says.
    side_from_config: bool,
}

impl StartPanels {
    /// As `saved_layout` left them, or as `config` says.
    fn new(
        config: &crate::config::Config,
        on: ExtensionSet,
        saved_layout: Option<&crate::restore::model::LayoutSnapshot>,
        bench: bool,
    ) -> Self {
        let sidebar_section = saved_layout.map(|l| l.sidebar_section).unwrap_or_default();
        let mut dock = match saved_layout {
            Some(l) => l.dock.clone().map_or_else(
                || crate::ui::dock::DockLayout::new(l.sidebar_open, l.sidebar_width),
                |mut d| {
                    d.normalize();
                    d
                },
            ),
            None => crate::ui::dock::DockLayout::new(
                config.layout.sidebar_open,
                config.layout.sidebar_width,
            )
            .with_tools_width(config.layout.tools_width),
        };
        // The browser panel and the floating explorer (SPEC 14).
        let mut browser = crate::browser::BrowserPanel::default();
        let mut explorer = (crate::ui::float::PanelMode::Docked, None, false);
        if let Some(l) = saved_layout
            && !bench
        {
            let b = &l.browser;
            browser.open = b.open && config.browser.embedded && on.contains(ExtensionId::Browser);
            // Since v0.17.0 the browser lives in the tools panel.
            browser.mode = crate::ui::float::PanelMode::Docked;
            browser.dock_width = b.dock_width.clamp(
                crate::browser::DOCK_WIDTH_RANGE.0,
                crate::browser::DOCK_WIDTH_RANGE.1,
            );
            browser.float_rect = b.float_rect;
            browser.page.url = b.url.clone();
            browser.device = b.device;
            browser.zoom = b
                .zoom
                .clamp(crate::browser::ZOOM_RANGE.0, crate::browser::ZOOM_RANGE.1);
            // Files and Changes no longer float: they are tools tabs.
            explorer = (crate::ui::float::PanelMode::Docked, l.explorer_float, false);
        }
        // The tools panel's tab: the browser if it was open, else the
        // section last shown.
        let tools_tab = if browser.open {
            crate::ui::sidebar::ToolsTab::Browser
        } else if sidebar_section == SidebarSection::Changes {
            crate::ui::sidebar::ToolsTab::Changes
        } else {
            crate::ui::sidebar::ToolsTab::Files
        };
        if browser.open {
            dock.set_open(SidebarSection::Files, true);
        }
        // Without a saved layout the panels dock where `layout.panels` says.
        let tools_side_from_config = saved_layout.is_none_or(|l| l.dock.is_none());
        if tools_side_from_config {
            let sides = config.layout.panels;
            dock.set_side(SidebarSection::Sessions, sides.sessions.into());
            dock.set_side(SidebarSection::Files, tools_side(sides, tools_tab).into());
        }
        Self {
            dock,
            browser,
            explorer,
            tools_tab,
            side_from_config: tools_side_from_config,
        }
    }
}

/// A read of the repository after an action of the panel.
struct ActionRead {
    generation: u64,
    repo: PathBuf,
    touched: Touched,
}

/// What an operation of the panel changes, for the open diffs.
#[derive(Debug, Clone, Default)]
struct Touched {
    /// `None`: any file.
    files: Option<Vec<PathBuf>>,
    /// The index is the same.
    keeps_index: bool,
    /// Whole files changed side of the index.
    whole: bool,
}

impl App {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        proxy: EventLoopProxy<UserEvent>,
        bench: Option<BenchRun>,
        settings: Settings,
        requested_profile: Option<String>,
        data_dir: Option<PathBuf>,
        themes_dir: Option<PathBuf>,
        history_store: Option<HistoryStore>,
        settings_worker: Option<SettingsWorker>,
        app_state: AppState,
        state_file: Option<PathBuf>,
        session_store: Option<crate::restore::store::SessionStore>,
        startup_session: (
            Option<Box<crate::restore::model::SessionFile>>,
            Option<String>,
        ),
        extensions: migrate::Startup,
        paths: Option<crate::config::paths::Paths>,
    ) -> Self {
        let mut settings = settings;
        settings.keymap = extensions_ui::keymap_of(&settings.config, extensions.on);
        let (restored_session, restore_notice) = startup_session;
        apply_ui_globals(&settings.config);
        let detect_ports = settings.config.browser.detect_ports
            && (extensions.on.contains(ExtensionId::Browser)
                || extensions.on.contains(ExtensionId::Api));
        let max_entries = settings.config.history.max_entries;
        let nav_tooltips = NavTooltips::build(&settings.keymap);
        // Deferred past the first frame in `after_present` (SPEC 20) so
        // `path-index` and `suggest-worker` never compete with GPU init.
        let command_index = CommandIndex::unready();
        let suggest_worker = None;
        let profiles = spawn_profile_detection();
        let layout_mode = settings.config.layout.mode;
        // The saved session's sidebar wins over the config's (SPEC 14).
        let saved_layout = restored_session.as_ref().map(|f| &f.layout);
        let sidebar_section = saved_layout.map(|l| l.sidebar_section).unwrap_or_default();
        let expanded_roots = saved_layout.map(|l| l.expanded.clone()).unwrap_or_default();
        let StartPanels {
            dock,
            browser,
            explorer,
            tools_tab,
            side_from_config: tools_side_from_config,
        } = StartPanels::new(
            &settings.config,
            extensions.on,
            saved_layout,
            bench.is_some(),
        );
        let dock_right_logical = 0.0;
        let ui_state = starting_ui_state(&settings.config, dock.is_open(SidebarSection::Sessions));
        let mut usage_monitor = crate::usage::UsageMonitor::new();
        usage_monitor.set_enabled(settings.config.ui.show_app_usage, &proxy);
        let code_colors = crate::config::code_theme::colors_of(
            &[],
            &settings.config.code_editor.theme,
            &settings.theme,
        );
        let snippet_index = crate::files::snippets::SnippetIndex::build(
            settings.config.code_editor.snippets.enabled,
            &settings.config.code_editor.snippets.by_language,
        );
        Self {
            extensions_in_file: settings.config.extensions.on(),
            extensions: extensions.on,
            extensions_step: extensions.step,
            extensions_ending: ExtensionSet::default(),
            extensions_stopping: ExtensionSet::default(),
            extensions_unsaved: ExtensionSet::default(),
            extensions_usage: Default::default(),
            closes_after_spawn: None,
            extensions_set_at: [None; ExtensionId::COUNT],
            paths,
            window: None,
            renderer: None,
            tabs: TabManager::new(),
            clipboard: ClipboardWorker::spawn(proxy.clone()),
            git_worker: GitWorker::spawn(proxy.clone()),
            scm_worker: ScmWorker::spawn(proxy.clone()),
            scm_pending: Vec::new(),
            scm_model: None,
            scm_remote_need: None,
            auto_fetch: Default::default(),
            scm_graph_drag: None,
            next_spawn_command: None,
            spawn_commands: std::collections::HashMap::new(),
            git_generation: 0,
            proxy,
            prompt: Prompt::None,
            hover_link: None,
            modifiers: Modifiers::default(),
            wheel: WheelAccel::default(),
            pointer: PointerState::default(),
            ui_state,
            text_cache: TextCache::new(),
            toasts: {
                let mut toasts = ToastManager::new();
                toasts.set_mode(settings.config.ui.animations);
                toasts
            },
            ui_draw: UiDrawList::default(),
            home_dir: std::env::var_os("USERPROFILE")
                .or_else(|| std::env::var_os("HOME"))
                .map(PathBuf::from)
                .or_else(dirs::home_dir),
            pointer_over_chrome: false,
            title: APP_NAME.to_owned(),
            frame_interval: refresh_interval(None),
            last_frame: None,
            redraw_at: None,
            bench,
            settings,
            layout_mode,
            dock,
            tools_side_from_config,
            panel_rects: Vec::new(),
            tab_bar: TabBarLayout::default(),
            sidebar: SidebarState {
                section: sidebar_section,
                ..SidebarState::default()
            },
            files_worker: None,
            files_generation: 0,
            files_op_seq: 0,
            files_pending_deletes: std::collections::HashMap::new(),
            files_root_override: None,
            files_watcher: None,
            files_watch_failed: false,
            files_watched: Vec::new(),
            index_redraw_at: None,
            editors: None,
            editors_scanning: false,
            pending_editor_open: None,
            viewer_request: 0,
            media_worker: None,
            markdown_worker: None,
            md_fetcher: None,
            mermaid_worker: None,
            media_details: false,
            api: None,
            #[cfg(feature = "sql")]
            sql: sql_ui::SqlUi::default(),
            api_menu_anchor: [0.0; 2],
            api_dialog_behind: None,
            api_pending_action: None,
            api_pending_palette: None,
            project_io: crate::project::io(),
            alerts: project_alerts::AlertsState::default(),
            alerts_io: crate::project::alerts_io(),
            search_io: crate::project_search::io(),
            search_generation: 0,
            project: None,
            api_env: api_ui::ApiEnv::default(),
            project_generation: 0,
            command_values: std::collections::HashMap::new(),
            pending_tasks: std::collections::HashMap::new(),
            quick_generation: 0,
            terminal_mru: Vec::new(),
            quick_create: None,
            api_keyring_hinted: None,
            api_owns_highlighter: false,
            api_owns_linter: false,
            api_paste_tab: None,
            media_shown: std::collections::HashMap::new(),
            viewer_dragging: false,
            viewer_autoscroll: None,
            scm_message_dragging: false,
            scm_message_last_click: None,
            highlight_worker: None,
            lint_worker: None,
            snippet_index,
            lsp_manager: None,
            lsp_statuses: std::collections::HashMap::new(),
            lsp_installs: std::collections::HashMap::new(),
            tools: Default::default(),
            lsp_dismissed: std::collections::HashSet::new(),
            lsp_next_request_id: 1,
            lsp_nav_stack: crate::lsp::nav::NavStack::default(),
            lsp_pending_jump: None,
            search_pending_select: None,
            lsp_hover_due: None,
            color_due: None,
            diff_worker: None,
            diff_layout_choice: None,
            changes: None,
            changes_generation: 0,
            outside_read: std::cell::Cell::new(0),
            action_reads: Vec::new(),
            changes_answered: false,
            repo_info: None,
            panel_resizing: None,
            sidebar_resize_pending: false,
            tab_drag: None,
            sidebar_tab_drag: None,
            last_tab_click: None,
            profiles,
            requested_profile,
            data_dir,
            code_themes: Vec::new(),
            code_colors,
            themes_dir,
            command_index: command_index.clone(),
            suggest: SuggestionEngine::with_sources(
                History::new(max_entries),
                command_index.clone(),
                suggest_worker,
            ),
            nav_tooltips,
            completion: None,
            pending_tab: None,
            editor_area: Rect::default(),
            editor_dragging: false,
            editor_last_click: None,
            copied_feedback: None,
            first_frame: None,
            hovered_block: None,
            window_focused: true,
            overlay_motion: OverlayMotion::default(),
            font_zoom: 0.0,
            ai_stats: None,
            ai_scanning: false,
            scrollbars: Scrollbars::default(),
            cursor_display: None,
            app_state,
            state_file,
            chrome_fallback: false,
            last_titlebar_click: None,
            #[cfg(windows)]
            snap: None,
            stats: Stats::default(),
            history_store,
            restored_session,
            restore_notice,
            deferred_restore: Vec::new(),
            pending_restore: std::collections::HashMap::new(),
            saved_mosaic: Vec::new(),
            closed_tabs: Vec::new(),
            tools_tab,
            mosaic: Default::default(),
            pane_drag: None,
            gutter_drag: None,
            gutter_last_press: None,
            pending_pane_resize: None,
            spawn_groups: std::collections::HashMap::new(),
            groups: Vec::new(),
            next_group: 0,
            next_spawn_group: None,
            group_focus: std::collections::HashMap::new(),
            spawn_slots: std::collections::HashMap::new(),
            pending_closes: Vec::new(),
            pending_force_closes: Vec::new(),
            pending_window_close: false,
            discard_dirty_on_close: false,
            viewer_last_click: None,
            editor_saves: std::collections::HashMap::new(),
            editor_recent_saves: std::collections::HashMap::new(),
            editor_after_save: None,
            app_menu: None,
            key_selection: None,
            shutdown: crate::shutdown::ShutdownState::Running,
            closing_records: std::collections::HashSet::new(),
            background_close: crate::shutdown::BackgroundClose::default(),
            ssh_stopping: crate::shutdown::BackgroundClose::default(),
            port_prober: None,
            browser,
            web: None,
            live_preview: None,
            #[cfg(test)]
            opened_outside: Vec::new(),
            browser_layout: Default::default(),
            browser_resizing: false,
            dock_right_logical,
            browser_pump_at: None,
            explorer_mode: explorer.0,
            explorer_float: explorer.1,
            explorer_float_open: explorer.2,
            explorer_float_rect: Rect::default(),
            float_drag: None,
            float_front: crate::ui::float::PanelKind::Browser,
            detached: Vec::new(),
            remote: None,
            remote_kept_closed: false,
            update: update_ui::UpdateState::default(),
            remote_generation: 0,
            solo: None,
            prompt_ctx: None,
            pending_detach: Vec::new(),
            render_gen: 0,
            main_render_gen: 0,
            usage_monitor,
            app_usage: None,
            usage_frame: false,
            reuse: Reuse::default(),
            pane_place: Default::default(),
            notify_worker: None,
            notify_limit: crate::notifications::RateLimit::default(),
            ports_enabled: Arc::new(std::sync::atomic::AtomicBool::new(detect_ports)),
            expanded_roots,
            pending_expand: Vec::new(),
            restore_order: std::collections::HashMap::new(),
            session_store,
            session_meta_dirty: false,
            session_meta_sent_at: None,
            settings_worker,
            ai_worker: None,
            ai_key_status: None,
            ai_key_asked: false,
            ai_generating: None,
            settings_ui: None,
            history_loaded: false,
            preload_records: Vec::new(),
            active_timer: ActiveTimer::new(false),
        }
    }

    fn active_tab(&self) -> Option<&Tab> {
        self.tabs.active()
    }

    fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.active_mut()
    }

    fn active_session(&self) -> Option<&TermSession> {
        self.tabs.active().map(|t| &t.session)
    }

    /// Window scale times `ui_scale` times the session zoom: `Ctrl+=` /
    /// `Ctrl+-` scale the whole interface with the terminal font (the
    /// browser page keeps its own zoom).
    fn effective_ui_scale(&self) -> f32 {
        let win_scale = self.renderer.as_ref().map_or(1.0, Renderer::scale);
        self.settings.config.ui_scale * win_scale * self.zoom_factor()
    }

    /// `ui_scale` with the session zoom, without the scale of the monitor.
    fn interface_scale(&self) -> f32 {
        self.settings.config.ui_scale * self.zoom_factor()
    }

    /// The session zoom as a factor of `font.size` (`1.0` without zoom).
    fn zoom_factor(&self) -> f32 {
        zoom_factor(self.settings.config.font.size, self.font_zoom)
    }

    /// Whether the horizontal tab bar should be visible under the current
    /// layout mode and the Sessions panel's state.
    fn show_tabs(&self) -> bool {
        self.layout_mode == LayoutMode::Tabs
            || (self.layout_mode == LayoutMode::Both
                && !self.dock.is_open(SidebarSection::Sessions))
    }

    /// `toggle_sidebar` (Ctrl+B): shows or hides the Sessions panel
    /// (no-op in `layout.mode: "tabs"`).
    fn toggle_sidebar(&mut self) {
        if self.layout_mode == LayoutMode::Tabs {
            return;
        }
        self.toggle_panel(SidebarSection::Sessions);
    }

    /// Begins inline renaming of `id`.
    fn start_rename_tab(&mut self, id: TabId) {
        let Some(tab) = self.tabs.get(id) else {
            return;
        };
        let initial = tab.display_title();
        if matches!(self.prompt, Prompt::Search | Prompt::PasteConfirm(_)) {
            self.show_bar(None);
        }
        self.prompt = Prompt::RenameTab { id, text: initial };
        self.schedule_redraw();
    }

    /// Commits an active inline tab rename, if any.
    fn commit_rename_tab(&mut self) {
        if let Prompt::RenameTab { id, text } = std::mem::replace(&mut self.prompt, Prompt::None) {
            self.tabs.rename(id, Some(text));
            self.sync_window_title();
            self.schedule_redraw();
        }
    }

    /// Current terminal grid dimensions for the window, or 80×24 before layout.
    fn current_term_size(&self) -> TermSize {
        if let (Some(window), Some(renderer)) = (&self.window, &self.renderer) {
            let px = window.inner_size();
            if px.width > 0 && px.height > 0 {
                return TermSize::from_pixels(
                    px.width,
                    px.height,
                    renderer.cell(),
                    renderer.padding(),
                    renderer.insets(),
                );
            }
        }
        TermSize { cols: 80, rows: 24 }
    }

    /// Builds a [`Launch`] for `profile`. If `profile` does not specify an
    /// explicit `cwd`, inherits `inherited_cwd` (the active tab's OSC 7 cwd)
    /// when available, falling back to home.
    fn build_launch(&self, profile: &Profile, inherited_cwd: Option<&PathBuf>) -> Launch {
        let start_dir = if profile.cwd.is_some() {
            profile.start_dir(&RealSystem)
        } else {
            inherited_cwd
                .cloned()
                .or_else(|| profile.start_dir(&RealSystem))
        };
        self.launch_in(profile, start_dir)
    }

    /// A [`Launch`] of `profile` started in `start_dir`.
    fn launch_in(&self, profile: &Profile, start_dir: Option<PathBuf>) -> Launch {
        log::debug!(
            "profile: {:?} ({}) in {:?}",
            profile.name,
            profile.command_line(),
            start_dir,
        );
        let nonce = new_nonce();
        let (command, integrated) = build_command(
            profile,
            self.data_dir.as_deref(),
            &nonce,
            start_dir.as_deref(),
            self.settings.config.blocks.enabled,
        );
        log::debug!(
            "shell integration: {}",
            if integrated { "on" } else { "off" }
        );
        Launch {
            command,
            nonce: if integrated { nonce } else { String::new() },
            // An SSH tab's cwd is on the host (SPEC 36).
            cwd: start_dir.filter(|_| profile.ssh.is_none()),
            save: self
                .session_store
                .as_ref()
                .map(crate::restore::store::SessionStore::sink),
            prelude: None,
            ports: None,
            ssh: profile.ssh.as_ref().map(|target| {
                Box::new(crate::ssh::session::SshLaunch {
                    profile: profile.name.clone(),
                    target: (**target).clone(),
                    integrate: integrated,
                    program: self.settings.config.ssh.command.clone(),
                })
            }),
            // Its bar says why, and offers to turn SSH on.
            disconnected: profile.ssh.is_some() && !self.ssh_usable(),
        }
    }

    /// Spawns a new tab asynchronously on the `tab-spawn` thread, inheriting
    /// the active tab's cwd when `profile` does not define one.
    fn spawn_tab(&mut self, profile: Profile) -> TabId {
        let id = self.tabs.allocate_id();
        let group = self
            .next_spawn_group
            .take()
            .unwrap_or_else(|| self.current_group());
        self.spawn_groups.insert(id, group);
        let inherited_cwd = self.active_tab().and_then(|t| t.cwd.clone());
        let mut launch = self.build_launch(&profile, inherited_cwd.as_ref());
        launch.ports = self.port_scanner(id);
        let size = self.current_term_size();
        TermSession::spawn_async(
            id,
            profile,
            launch,
            size,
            self.proxy.clone(),
            self.settings.config.clone(),
        );
        id
    }

    /// Resolves the default profile from `config.json`.
    fn default_profile(&self) -> Profile {
        self.startup_profile(None, &mut Vec::new())
    }

    fn startup_profile(&self, name: Option<&str>, warnings: &mut Vec<ConfigWarning>) -> Profile {
        let ssh_on = self.extension_on(ExtensionId::Ssh);
        resolve_startup(name, &self.settings.config, ssh_on, warnings)
    }

    /// The default profile for a tab that the user opens; says so when it
    /// is not the one they chose because SSH is off (SPEC 42).
    fn profile_for_new_tab(&mut self) -> Profile {
        let mut warnings = Vec::new();
        let profile = self.startup_profile(None, &mut warnings);
        // The others were said when xlr8 started.
        if let Some(notice) = warnings.iter().find(|w| w.path.is_empty()) {
            self.push_toast(ToastKind::Warning, notice.to_string());
        }
        profile
    }

    /// Detected profiles merged with the `profiles` of the current config
    /// (hidden ones included). `None` until background detection finishes.
    /// The merge is cheap: config edits show up at once (SPEC 10).
    fn merged_profiles(&self) -> Option<Vec<Profile>> {
        let guard = self
            .profiles
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let detected = guard.as_ref()?.clone();
        drop(guard);
        let mut profiles = merge(
            detected,
            &self.settings.config.profiles,
            self.home_dir.as_deref(),
            &mut Vec::new(),
        );
        if !self.extension_on(ExtensionId::Ssh) {
            profiles.retain(|p| p.ssh.is_none());
        }
        Some(profiles)
    }

    /// Visible shell profiles (detected + custom, excluding `hidden: true`).
    /// Falls back to the default profile if background detection has not finished.
    fn visible_profiles(&self) -> Vec<Profile> {
        match self.merged_profiles() {
            Some(all) => all.into_iter().filter(|p| !p.hidden).collect(),
            None => vec![self.default_profile()],
        }
    }

    /// Opens the profile dropdown menu anchored at `anchor` (or centered if `None`).
    fn open_profile_menu(&mut self, anchor: Option<Rect>) {
        let profiles = self.visible_profiles();
        if profiles.is_empty() {
            self.push_toast(
                ToastKind::Warning,
                "No visible shell profiles configured".to_owned(),
            );
            return;
        }
        if matches!(self.prompt, Prompt::Search | Prompt::PasteConfirm(_)) {
            self.show_bar(None);
        }
        self.prompt = Prompt::ProfileMenu(ProfileMenuState::new(profiles, anchor));
        self.scan_ssh();
        self.schedule_redraw();
    }

    /// Reads `~/.ssh/config` and finds `ssh` for a list that just opened
    /// (SPEC 36); the answer lives with the list.
    fn scan_ssh(&self) {
        if !self.extension_on(ExtensionId::Ssh) {
            return;
        }
        crate::ssh::spawn_scan(
            self.settings.config.ssh.clone(),
            self.home_dir.clone(),
            self.proxy.clone(),
        );
    }

    fn on_ssh_config(&mut self, scan: crate::ssh::config_file::SshScan) {
        if !self.extension_on(ExtensionId::Ssh) {
            return;
        }
        let imported =
            crate::shell::profiles::imported(&scan.hosts, &self.settings.config.profiles);
        if let Some(state) = self.settings_ui.as_mut()
            && state.page == SettingsPage::Ssh
        {
            state.ssh.scan = Some(scan);
            self.schedule_redraw();
            return;
        }
        match &mut self.prompt {
            Prompt::ProfileMenu(menu) => menu.add_ssh(imported, scan.program.as_deref()),
            Prompt::Palette(palette) if palette.mode == PaletteMode::Actions => {
                palette.add_ssh(imported, scan.program.as_deref());
            }
            _ => return,
        }
        self.schedule_redraw();
    }

    /// Activates row `index` of the profile menu: a new tab, or why the
    /// host cannot open.
    fn pick_profile(&mut self, menu: ProfileMenuState, index: usize) {
        if menu.disabled(index) {
            self.no_ssh_notice();
        } else if let Some(profile) = menu.profiles.into_iter().nth(index) {
            self.spawn_tab(profile);
        }
    }

    pub(crate) fn no_ssh_notice(&mut self) {
        self.toasts.push_with_action(
            ToastKind::Warning,
            crate::ssh::NO_PROGRAM.to_owned(),
            Some(crate::ui::toast::ToastAction::OpenGuide(
                crate::ssh::GUIDE_URL,
            )),
            Instant::now(),
        );
        self.schedule_redraw();
    }

    /// Updates renderer, overlay, title and git state after switching tabs.
    fn on_active_tab_changed(&mut self) {
        if let Some(tab) = self.tabs.active() {
            let restore = self.settings.config.layout.maximize_on_switch
                == crate::config::MaximizeOnSwitch::Restore;
            let previous = self.group_focus.insert(tab.group, tab.id);
            self.mosaic
                .focus_moved(tab.group, previous, tab.id, restore);
        }
        self.clear_attention();
        if let Some(tab) = self.tabs.active().filter(|t| t.view.is_terminal()) {
            let id = tab.id;
            self.terminal_mru.retain(|&t| t != id);
            self.terminal_mru.insert(0, id);
            self.terminal_mru.truncate(32);
        }
        self.hover_link = None;
        self.completion = None;
        self.pending_tab = None;
        if !matches!(
            self.prompt,
            Prompt::None | Prompt::Stats(_) | Prompt::Extensions(_)
        ) {
            if matches!(self.prompt, Prompt::RenameTab { .. }) {
                self.commit_rename_tab();
            } else {
                self.prompt = Prompt::None;
                self.show_bar(None);
            }
        }
        if let Some(size) = self.window.as_ref().map(|w| w.inner_size()) {
            self.resize_session(size);
        }
        if let Some(id) = self.tabs.active_id() {
            self.tab_bar.ensure_visible(id);
            self.sidebar.ensure_visible(id);
        }
        if let Some(renderer) = &mut self.renderer {
            renderer.damage_all();
        }
        self.sync_window_title();
        self.request_git_refresh();
        self.sync_files_root(false);
        self.schedule_redraw();
    }

    /// Whether what `tab`, already closed, had is worth giving back to the
    /// system: a large text, or the last window of an extension (SPEC 43).
    fn frees_memory(&self, tab: &Tab) -> bool {
        use crate::ui::viewer::TabView;
        let same = |other: &Tab| match &tab.view {
            #[cfg(feature = "sql")]
            TabView::Sql(_) => matches!(other.view, TabView::Sql(_)),
            TabView::Api(_) => matches!(other.view, TabView::Api(_)),
            _ => other.profile.ssh.is_some(),
        };
        match &tab.view {
            TabView::File(_) | TabView::Diff(_) => tab.view.text_bytes() > LARGE_TEXT,
            TabView::Terminal if tab.profile.ssh.is_none() => false,
            _ => !self.tabs.tabs().iter().any(same),
        }
    }

    /// Closes `id`, kills its child process immediately, and exits the event
    /// loop if it was the last tab.
    fn close_tab(&mut self, id: TabId, event_loop: &ActiveEventLoop) {
        let index = self.tabs.index_of(id).unwrap_or_default();
        let Some((mut tab, mut active_changed)) = self.tabs.close(id) else {
            return;
        };
        if self.frees_memory(&tab) {
            memory::give_back_soon();
        }
        // Its task's state goes with it.
        if tab.task.take().is_some() {
            self.project_refresh_rows();
        }
        self.remember_closed(&tab, index);
        // The focus stays in the closed window's group while it has windows.
        if self.tabs.active().is_some_and(|t| t.group != tab.group) {
            let target = self
                .group_focus
                .get(&tab.group)
                .copied()
                .filter(|&t| t != id && self.tabs.get(t).is_some_and(|x| x.group == tab.group))
                .or_else(|| {
                    let same: Vec<TabId> = self
                        .tabs
                        .tabs()
                        .iter()
                        .filter(|t| t.group == tab.group)
                        .map(|t| t.id)
                        .collect();
                    same.last().copied()
                });
            if let Some(target) = target
                && self.tabs.activate_id(target)
            {
                active_changed = true;
            }
        }
        // Busy: stopped in the background, the tab is gone already (SPEC 14).
        self.close_session(tab.session);
        self.session_tab_closed(id);
        self.notify_limit.forget(id);
        if self.tabs.is_empty() {
            // The last shell exited: saved (with no tabs) before exiting.
            if !matches!(self.shutdown, crate::shutdown::ShutdownState::Saving { .. }) {
                self.finish_stopping(Instant::now(), event_loop);
            }
            return;
        }
        if !tab.view.is_terminal() {
            let view = std::mem::take(&mut tab.view);
            self.forget_highlights(view);
            self.sync_watch();
        }
        if active_changed {
            self.on_active_tab_changed();
        } else {
            self.schedule_redraw();
        }
        self.tidy_groups();
        self.relayout();
    }

    /// The shell to launch: the profile resolved from `--profile` and
    /// `config.json`, started in its directory (home by default). Also the
    /// toast warning when the requested profile does not exist, and the
    /// resolved profile for the chrome bars.
    fn startup_launch(&self) -> (Launch, Option<String>, Profile) {
        let mut warnings = Vec::new();
        let profile = self.startup_profile(self.requested_profile.as_deref(), &mut warnings);
        for warning in &warnings {
            log::warn!("profile: {warning}");
        }
        let notice = warnings.first().map(ToString::to_string);
        let launch = self.build_launch(&profile, None);
        (launch, notice, profile)
    }

    /// Computes and stores the active tab's [`InputMode`].
    fn sync_active_input_mode(&mut self) -> InputMode {
        if self.bench.as_ref().is_some_and(BenchRun::forces_classic) {
            if let Some(tab) = self.tabs.active_mut() {
                tab.input_mode = InputMode::Classic;
            }
            return InputMode::Classic;
        }
        let blocks_enabled = self.settings.config.blocks.enabled;
        let Some(tab) = self.tabs.active_mut() else {
            return InputMode::Classic;
        };
        let (integrated, has_running) = {
            let log = tab
                .session
                .command_log()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (log.is_integrated(), log.current().is_some())
        };
        let term_mode = tab.session.mode();
        // A disconnected SSH tab has no prompt to type at.
        let integrated = integrated && !ssh_ui::is_down(&tab.session);
        let mode = compute_input_mode(integrated, blocks_enabled, has_running, term_mode);
        tab.input_mode = mode;
        mode
    }

    /// Active tab's current [`InputMode`] (without mutating).
    fn active_input_mode(&self) -> InputMode {
        self.tabs
            .active()
            .map_or(InputMode::Classic, |t| t.input_mode)
    }

    /// True when the active tab is rendering in blocks view (`Editor` or `DirectCommand`).
    fn blocks_view_active(&self) -> bool {
        matches!(
            self.active_input_mode(),
            InputMode::Editor | InputMode::DirectCommand
        ) && !self.viewer_active()
    }

    /// Whether finished commands and focused time are being recorded:
    /// `history.enabled` and not paused from the palette (SPEC 09).
    fn recording_history(&self) -> bool {
        self.settings.config.history.enabled
            && !self.suggest.history().is_paused()
            && self.bench.is_none()
    }

    /// Ghost text the active editor shows now: `InputMode::Editor`, the
    /// suggestion engine's conditions (single line, cursor at the end, no
    /// selection) and the tab's project.
    fn active_ghost(&self) -> Option<String> {
        if self.active_input_mode() != InputMode::Editor || self.completion.is_some() {
            return None;
        }
        let tab = self.tabs.active()?;
        self.suggest.ghost_for(
            tab.editor.text(),
            tab.editor.cursor(),
            tab.editor.has_selection(),
            tab.project_root.as_deref(),
            unix_secs(std::time::SystemTime::now()),
        )
    }

    /// The history changed: an open `Ctrl+R` search searches again (its
    /// results are indices into the history).
    fn reset_history_search(&mut self) {
        if let Prompt::HistorySearch(state) = &mut self.prompt {
            state.reset(
                self.suggest.history(),
                unix_secs(std::time::SystemTime::now()),
            );
            self.schedule_redraw();
        }
    }

    /// An input event: credits focused time, saved every 30 s of use.
    fn note_activity(&mut self) {
        self.active_timer.activity(Instant::now());
        if self.active_timer.pending() >= Duration::from_secs(30) {
            self.flush_active_time();
        }
    }

    /// Moves the credited focused time to today's statistics.
    fn flush_active_time(&mut self) {
        if !self.recording_history() {
            self.active_timer.discard();
            return;
        }
        let secs = self.active_timer.take_secs();
        if secs == 0 {
            return;
        }
        let day = crate::localtime::local_date(std::time::SystemTime::now());
        self.stats.add_active_time(&day, secs);
        if let Some(store) = &self.history_store {
            store.send(StoreEvent::ActiveTime { day, secs });
        }
    }

    /// Hot reload of the `history` section: a lower `max_entries` trims the
    /// history (memory and file); disabling drops unsaved focused time.
    fn apply_history_config(&mut self, old: &crate::config::HistoryConfig) {
        let new = self.settings.config.history.clone();
        if new.max_entries != old.max_entries {
            self.suggest
                .history_mut()
                .set_max_entries(new.max_entries, unix_secs(std::time::SystemTime::now()));
            if let Some(store) = &self.history_store {
                store.send(StoreEvent::SetMaxEntries(new.max_entries));
            }
        }
        if !new.enabled {
            self.active_timer.discard();
        }
    }

    /// Pushes a toast notification and schedules a redraw.
    fn push_toast(&mut self, kind: ToastKind, text: String) {
        self.toasts.push(kind, text, Instant::now());
        self.schedule_redraw();
    }

    /// Requests a background git status lookup/refresh for `cwd` (skipped in `--bench`).
    fn request_git_for(&self, cwd: PathBuf, force_refresh: bool) {
        if self.bench_without_git() {
            return;
        }
        // The same triggers refresh the file tree's badges.
        if force_refresh && self.active_tab().and_then(|t| t.cwd.as_deref()) == Some(cwd.as_path())
        {
            self.request_changes();
        }
        self.git_worker.request(cwd, force_refresh);
    }

    /// Requests a git status lookup for the active tab's cwd (using cache if warm).
    fn request_git_refresh(&self) {
        let Some(cwd) = self.active_tab().and_then(|t| t.cwd.clone()) else {
            return;
        };
        self.request_git_for(cwd, false);
    }

    /// Forces a deduplicated git status refresh across all open tabs' unique cwds.
    fn refresh_all_git_statuses(&self) {
        if self.bench_without_git() {
            return;
        }
        // Refresh the visible SCM panel first so Commit/Push updates land
        // without waiting behind background tabs' git status checks.
        self.request_changes();
        let cwds = self.tabs.tabs().iter().filter_map(|t| t.cwd.clone());
        self.git_worker.request_many(cwds);
    }

    /// What an action of the panel on `repo` changed, read again at once.
    /// Returns the generation of that read.
    fn refresh_after_action(&mut self, repo: &Path, scope: RefreshScope, touched: Touched) -> u64 {
        if self.bench_without_git() {
            return self.changes_generation;
        }
        let tree = self.sidebar.files.tree.as_ref();
        let mut cwds: Vec<PathBuf> = Vec::new();
        for cwd in self.tabs.tabs().iter().filter_map(|t| t.cwd.as_ref()) {
            if !cwds.contains(cwd) {
                cwds.push(cwd.clone());
            }
        }
        let panel = tree
            .filter(|_| self.explorer_visible())
            .map(|tree| tree.root.clone());
        let shows = panel.is_some();
        let generation = self.git_worker.refresh_after_action(ActionRefresh {
            panel,
            cwds,
            // It may have made a repository, or touched others.
            repo: (scope != RefreshScope::All).then(|| repo.to_path_buf()),
            scope,
            files: touched.files.clone(),
            whole: touched.whole,
        });
        if shows {
            self.action_reads.push(ActionRead {
                generation,
                repo: repo.to_path_buf(),
                touched,
            });
        }
        generation
    }

    /// Recomputes the code theme's colors, after the app theme, the chosen
    /// code theme or the themes on disk changed (SPEC 22).
    fn refresh_code_colors(&mut self) {
        self.code_colors = crate::config::code_theme::colors_of(
            &self.code_themes,
            &self.settings.config.code_editor.theme,
            &self.settings.theme,
        );
    }

    /// Opens a context menu and repaints at once, without waiting for the
    /// frame pacing (SPEC 22).
    fn show_context_menu(&mut self, menu: files_ui::FileMenu) {
        self.prompt = Prompt::ContextMenu(Box::new(menu));
        self.reuse.ask_all();
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    /// Offers an event to each stage of `order` until one takes it.
    fn run_stages<S: Copy>(order: &[(&str, S)], mut offer: impl FnMut(S) -> bool) {
        for (_, stage) in order {
            if offer(*stage) {
                return;
            }
        }
    }

    /// Reads the AI agents' logs on the `ai-usage` thread (SPEC 12); the
    /// result comes back as [`UserEvent::AiUsageReady`].
    fn start_ai_scan(&mut self) {
        if self.ai_scanning {
            return;
        }
        self.ai_scanning = true;
        let proxy = self.proxy.clone();
        let bench = self.bench_ai_logs();
        let spawned = std::thread::Builder::new()
            .name("ai-usage".to_owned())
            .spawn(move || {
                use crate::history::ai_usage;
                let stats = match bench {
                    Some((home, file)) => ai_usage::scan_and_save_in(Some(home), Some(file)),
                    None => ai_usage::scan_and_save(),
                };
                let _ = proxy.send_event(UserEvent::AiUsageReady(Box::new(stats)));
            });
        if let Err(err) = spawned {
            log::warn!("ai usage: cannot start the reader: {err}");
            self.ai_scanning = false;
        }
    }

    /// Terminal font of `font.size` plus the session zoom.
    fn font_params(&self) -> FontParams {
        content_font(&self.settings.config, self.font_zoom)
    }

    /// Opens the welcome screen with the real shortcuts (SPEC 12).
    fn open_welcome(&mut self) {
        let platform = crate::bindings::Platform::current();
        let keymap = &self.settings.keymap;
        let state = WelcomeState::new(|action| {
            keymap
                .combo_of(action)
                .map(|c| crate::bindings::format_combo_label(c, platform))
        });
        self.prompt = Prompt::Welcome(state);
        self.schedule_redraw();
    }

    /// A press on the welcome screen.
    fn welcome_button(&mut self, hit: Option<WidgetId>) {
        match hit {
            Some(WidgetId::WelcomeStart) => self.dismiss_welcome(),
            Some(WidgetId::WelcomeExtensions) => {
                self.dismiss_welcome();
                self.ensure_extensions_view();
            }
            _ => {}
        }
    }

    /// Closes the welcome screen; the first time, records it in
    /// `state.json` (off the UI thread).
    fn dismiss_welcome(&mut self) {
        if !matches!(self.prompt, Prompt::Welcome(_)) {
            return;
        }
        self.prompt = Prompt::None;
        if !self.app_state.welcome_seen {
            self.app_state.welcome_seen = true;
            if let Some(path) = &self.state_file {
                self.app_state.save_in_background(path.clone());
            }
        }
        self.schedule_redraw();
    }
}

/// Runs `work` on its own short-lived thread. `false` if it did not start.
fn run_in_background(name: &str, work: impl FnOnce() + Send + 'static) -> bool {
    let spawned = std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(work);
    if let Err(err) = &spawned {
        log::warn!("{name} thread failed to start: {err}");
    }
    spawned.is_ok()
}

/// The session zoom (`font_zoom` points over `font_size`) as a factor:
/// `Ctrl+=` / `Ctrl+-` scale the interface with the terminal font.
fn zoom_factor(font_size: f32, font_zoom: f32) -> f32 {
    let base = font_size.max(1.0);
    let (min, max) = crate::config::FONT_SIZE_RANGE;
    ((base + font_zoom).clamp(min, max) / base).clamp(0.25, 4.0)
}

/// The terminals' font: `font.size` plus the session zoom `font_zoom`, at
/// `layout.content_zoom`.
fn content_font(config: &crate::config::Config, font_zoom: f32) -> FontParams {
    let mut params = FontParams::from(&config.font);
    let (min, max) = crate::config::FONT_SIZE_RANGE;
    params.size = ((params.size + font_zoom) * config.layout.content_zoom).clamp(min, max);
    params
}

/// Side of the tools panel when it opens on `tab` (`layout.panels`).
fn tools_side(
    sides: crate::config::PanelSidesConfig,
    tab: crate::ui::sidebar::ToolsTab,
) -> crate::config::PanelSide {
    match tab {
        crate::ui::sidebar::ToolsTab::Changes => sides.changes,
        _ => sides.files,
    }
}

/// winit's Option-as-Alt mode for `option_as_meta` (macOS only).
#[cfg(target_os = "macos")]
pub fn option_as_alt(meta: crate::config::OptionAsMeta) -> winit::platform::macos::OptionAsAlt {
    use crate::config::OptionAsMeta;
    use winit::platform::macos::OptionAsAlt;
    match meta {
        OptionAsMeta::None => OptionAsAlt::None,
        OptionAsMeta::Both => OptionAsAlt::Both,
        OptionAsMeta::Left => OptionAsAlt::OnlyLeft,
        OptionAsMeta::Right => OptionAsAlt::OnlyRight,
    }
}

/// A prompt in the overlay row or inline editor that takes the keyboard.
enum Prompt {
    None,
    /// Waiting for Enter (paste) or Esc (cancel) on a multi-line paste.
    PasteConfirm(String),
    /// The search bar (state lives on the active [`Tab::search`]).
    Search,
    /// Inline tab title editor (`Enter` saves, `Esc` cancels).
    RenameTab {
        id: TabId,
        text: String,
    },
    /// Profile selector dropdown menu.
    ProfileMenu(ProfileMenuState),
    /// The port forwardings of an SSH tab (SPEC 36).
    Forwards(crate::ui::forwards_menu::ForwardsMenu),
    /// Centered fuzzy command palette modal.
    Palette(Box<PaletteState>),
    /// `Ctrl+R` fuzzy history search above the input editor (SPEC 09).
    HistorySearch(Box<HistorySearchState>),
    /// Usage statistics modal (SPEC 09).
    Stats(StatsPanelState),
    /// The Extensions view (SPEC 42).
    Extensions(Box<crate::ui::extensions::ExtensionsPanelState>),
    /// «Turn off SQL Client?», over that view.
    ExtensionConfirm(Box<extensions_ui::ExtensionConfirm>),
    /// Welcome screen (SPEC 12).
    Welcome(WelcomeState),
    /// The sidebar's search field has the keyboard (SPEC 12); the text
    /// is the active section's filter.
    SidebarSearch,
    /// The Files tree has the keyboard (SPEC 13).
    FilesTree,
    /// The project search: one of its fields, or its results (SPEC 35).
    ProjectSearch,
    /// Inline create/rename input inside the Files tree (SPEC 18).
    FilesInlineEdit,
    /// Confirmation dialog for deleting files or folders in Files (SPEC 18).
    FilesConfirm(Box<crate::ui::confirm_dialog::ConfirmDialog<files_ui::FilesConfirm>>),
    /// Confirmation dialog for unsaved code editor changes (SPEC 18).
    EditorConfirm(Box<crate::ui::confirm_dialog::ConfirmDialog<viewer_ui::EditorConfirm>>),
    /// The Source Control file list has the keyboard (SPEC 17).
    ScmList,
    /// The commit message box has the keyboard (SPEC 17).
    ScmMessage,
    /// A context menu of a Files or Changes row (SPEC 13).
    ContextMenu(Box<files_ui::FileMenu>),
    /// `Close xlr8?` / `Close this tab?` (SPEC 14, `session.confirm_close`).
    CloseConfirm(crate::ui::close_dialog::CloseDialog),
    /// The branch picker of the Source Control panel (SPEC 17).
    BranchPicker(Box<crate::ui::scm::branch_picker::BranchPicker>),
    /// A Source Control question (SPEC 17): discard, and later the others.
    ScmConfirm(Box<crate::ui::confirm_dialog::ConfirmDialog<scm_ui::ScmConfirm>>),
    /// The Browser menu (SPEC 14).
    BrowserMenu(crate::ui::browser_menu::BrowserMenu),
    /// The built-in browser's address field (SPEC 14).
    BrowserUrl,
    /// The floating explorer's search field (SPEC 14).
    FloatSearch,
    /// The API tree, its filter or a name in it has the keyboard (SPEC 28).
    ApiTree,
    /// Cut, copy and paste of a settings text field.
    SettingsMenu(Box<settings_text_ui::SettingsMenu>),
    /// The SQL tree or its filter has the keyboard (SPEC 37).
    #[cfg(feature = "sql")]
    SqlTree,
    #[cfg(feature = "sql")]
    SqlMenu(Box<sql_ui::SqlMenu>),
    /// Delete, unlock writes or close with a transaction open.
    #[cfg(feature = "sql")]
    SqlConfirm(Box<crate::ui::confirm_dialog::ConfirmDialog<sql_ui::SqlConfirm>>),
    #[cfg(feature = "sql")]
    SqlPassword(Box<crate::ui::sql::dialog::PasswordDialog>),
    /// A menu of the API client.
    ApiMenu(Box<api_ui::ApiMenu>),
    /// An API client question (delete, send again).
    ApiConfirm(Box<crate::ui::confirm_dialog::ConfirmDialog<api_ui::ApiConfirm>>),
    /// The environments dialog.
    ApiDialog(Box<api_ui::ApiDialog>),
    /// Allow a new device, or what to do with the connected one (SPEC 29).
    RemoteConfirm(Box<crate::ui::confirm_dialog::ConfirmDialog<remote_ui::RemoteAsk>>),
    /// `Kill process` of the Project tab's ports (SPEC 32).
    KillConfirm(Box<crate::ui::confirm_dialog::ConfirmDialog<project_ports::KillAsk>>),
}

impl ApplicationHandler<UserEvent> for App {
    /// Every exit path ends here: flush the history and statistics, waiting
    /// at most 1 s (SPEC 09).
    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        // The Serve route stays, so quitting never waits for Tailscale.
        self.remote = None;
        self.api_shutdown();
        self.flush_active_time();
        if let Some(store) = &mut self.history_store {
            store.shutdown(Duration::from_secs(1));
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title(APP_NAME)
            .with_window_icon(crate::ui::logo::window_icon())
            .with_inner_size(DEFAULT_SIZE)
            .with_decorations(!self.custom_chrome());
        let attrs = self.restored_window_attrs(event_loop, attrs);
        #[cfg(windows)]
        let attrs = {
            use winit::platform::windows::WindowAttributesExtWindows;
            // The system shadow (and snap) also for the undecorated window.
            attrs.with_undecorated_shadow(true)
        };
        #[cfg(target_os = "macos")]
        let attrs = {
            use winit::platform::macos::WindowAttributesExtMacOS;
            attrs
                .with_option_as_alt(option_as_alt(self.settings.config.behavior.option_as_meta))
                .with_titlebar_transparent(true)
                .with_fullsize_content_view(true)
                .with_title_hidden(true)
        };
        let window = match event_loop.create_window(attrs) {
            Ok(window) => {
                window.set_cursor(CursorIcon::Text);
                #[cfg(windows)]
                {
                    chrome::win::round_corners(&window);
                    self.snap = chrome::win::install(&window);
                    if let Some(snap) = &self.snap {
                        snap.set_enabled(self.custom_chrome());
                    }
                }
                Arc::new(window)
            }
            Err(err) => {
                log::error!("failed to create window: {err}");
                event_loop.exit();
                return;
            }
        };
        bench::note_rss(bench::RssStep::Window);
        let mut renderer = match Renderer::new(
            Arc::clone(&window),
            &self.settings.theme,
            &self.font_params(),
            self.settings.config.padding,
            self.settings.config.gpu.power_preference,
            self.bench.as_ref().is_some_and(|b| b.interact.is_some()),
        ) {
            Ok(renderer) => renderer,
            Err(err) => {
                log::error!("failed to initialize GPU renderer: {err}");
                event_loop.exit();
                return;
            }
        };
        let px = window.inner_size();
        let eff_scale = self.interface_scale() * renderer.scale();
        // The panels open at their width at once (no slide at startup).
        let now = Instant::now();
        for (key, side) in [
            (AnimKey::SidebarWidth, crate::ui::dock::DockSide::Left),
            (AnimKey::DockRightWidth, crate::ui::dock::DockSide::Right),
        ] {
            let target = self.dock_target_logical(side, px.width, eff_scale);
            self.ui_state.anims.set_immediate(key, target, now);
        }
        let sb_w = self.dock_px(px.width, eff_scale, now);
        let insets = self.initial_pane_insets(
            self.interface_scale(),
            renderer.scale(),
            px.width,
            px.height,
            sb_w,
            0.0,
            self.dock_right_logical,
        );
        renderer.set_insets(insets);
        let size = TermSize::from_pixels(
            px.width,
            px.height,
            renderer.cell(),
            renderer.padding(),
            renderer.insets(),
        );
        // The saved session (SPEC 14): its active tab starts here, the others
        // on `tab-spawn`. With `--profile`, that tab starts here and is the
        // active one, after the restored tabs.
        let mut notices = Vec::new();
        let mut plan = match self.restored_session.take() {
            Some(file) if !file.tabs.is_empty() => {
                let active = file.active_tab.min(file.tabs.len() - 1);
                self.saved_mosaic.clone_from(&file.layout.mosaic);
                self.sql_saved_windows(&file.sql_windows);
                let plan = self.restore_plan(&file, &mut notices);
                // The groups in their saved order (the active tab starts
                // first, wherever its group was).
                for restore in &plan {
                    if let Some(name) = &restore.pending.group {
                        self.group_named(name);
                    }
                }
                Some((plan, active))
            }
            _ => None,
        };
        let restored_first = match &mut plan {
            Some((plan, active)) if self.requested_profile.is_none() && self.bench.is_none() => {
                Some(plan.remove(*active))
            }
            _ => None,
        };
        let (launch, notice, profile, first_pending) = match (
            self.bench.as_ref().and_then(|r| r.file.as_ref()),
            restored_first,
        ) {
            (Some(file), _) => {
                let mut launch = Launch::classic(bench::command(file));
                // `--bench session`: its output is saved too.
                launch.save = self
                    .session_store
                    .as_ref()
                    .map(crate::restore::store::SessionStore::sink);
                (
                    launch,
                    None,
                    Profile::detected(APP_NAME, PathBuf::from("bench")),
                    None,
                )
            }
            (None, Some(first)) => (first.launch, None, first.profile, Some(first.pending)),
            // A normal run, or `--bench typing` (the real shell).
            (None, None) => {
                let (launch, notice, profile) = self.startup_launch();
                (launch, notice, profile, None)
            }
        };
        let initial_cwd = launch.cwd.clone();
        let tab_id = self.tabs.allocate_id();
        let mut launch = launch;
        launch.ports = self.port_scanner(tab_id);
        match TermSession::spawn(
            tab_id,
            launch,
            size,
            self.proxy.clone(),
            &self.settings.config,
        ) {
            Ok(session) => {
                let mut tab = Tab::new(tab_id, session, profile, initial_cwd);
                tab.group = self.current_group();
                if let Some(pending) = &first_pending {
                    self.apply_restore(&mut tab, pending);
                }
                self.tabs.push_and_activate(tab);
                self.tidy_groups();
                if let Some(view) = first_pending.as_ref().and_then(|p| p.view.as_ref()) {
                    self.restore_view(tab_id, view);
                }
            }
            Err(err) => {
                log::error!("failed to start shell session: {err}");
                event_loop.exit();
                return;
            }
        }
        if let Some(run) = &mut self.bench {
            renderer.enable_stats();
            run.started = Some(Instant::now());
            if let Some(typing) = &mut run.typing {
                typing.deadline = Some(Instant::now() + TYPING_EDITOR_TIMEOUT);
            }
        }
        self.renderer = Some(renderer);
        let millihertz = window
            .current_monitor()
            .and_then(|monitor| monitor.refresh_rate_millihertz());
        self.frame_interval = refresh_interval(millihertz);
        log::debug!(
            "frame interval: {:.2} ms",
            self.frame_interval.as_secs_f64() * 1000.0
        );
        window.request_redraw();
        self.window = Some(window);
        // A session restored with the tools panel open: its folder is known.
        self.sync_files_root(false);
        if self.settings.config.appearance.opacity < 1.0 {
            self.sync_transparency();
        }
        self.request_git_refresh();
        // The other restored tabs start right after the first frame: their
        // shells and their saved output never delay it (SPEC 14).
        if let Some((plan, _)) = plan {
            self.deferred_restore = plan;
        }
        // Nothing else to wait for: the groups take their saved arrangement.
        if self.deferred_restore.is_empty() {
            self.apply_saved_mosaic();
        }
        self.mark_session_dirty();
        for text in notice
            .into_iter()
            .chain(self.restore_notice.take())
            .chain(notices)
        {
            self.push_toast(ToastKind::Warning, text);
        }
        // First run: the welcome screen (SPEC 12).
        if self.state_file.is_some() && !self.app_state.welcome_seen {
            self.open_welcome();
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        self.handle_user_event(event_loop, event);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.settle_extensions();
        self.sync_project();
        self.sync_api_env();
        #[cfg(feature = "sql")]
        self.sql_restore_pending();
        for id in std::mem::take(&mut self.pending_force_closes) {
            self.close_tab(id, event_loop);
        }
        for id in std::mem::take(&mut self.pending_closes) {
            self.request_close_tab(id, event_loop);
        }
        if self.pending_window_close {
            self.pending_window_close = false;
            self.request_close(event_loop);
        }
        // A scrollbar or bell flash past its deadline costs one redraw to
        // remove it.
        let now = Instant::now();
        // The external editors are listed once, after the first frame, so no
        // context menu has to start it (SPEC 22). Returns at once later.
        if self.first_frame.is_some() {
            self.detect_editors(false);
        }
        self.bench_typing_tick(now, event_loop);
        self.bench_files_tick(now, event_loop);
        self.bench_perf_tick(now, event_loop);
        self.bench_interact_tick(now, event_loop);
        self.bench_scm_tick(now, event_loop);
        self.bench_api_tick(now, event_loop);
        self.bench_project_tick(now, event_loop);
        self.bench_workspace_tick(now, event_loop);
        #[cfg(feature = "sql")]
        self.bench_sql_tick(now, event_loop);
        self.bench_ssh_tick(now, event_loop);
        self.bench_extensions_tick(now, event_loop);
        let bench_extensions_at = self
            .bench
            .as_ref()
            .and_then(|r| r.extensions.as_ref())
            .and_then(|r| r.deadline);
        let bench_ssh_at = self
            .bench
            .as_ref()
            .and_then(|r| r.ssh.as_ref())
            .and_then(|p| p.deadline);
        #[cfg(not(feature = "sql"))]
        let bench_sql_at: Option<Instant> = None;
        #[cfg(feature = "sql")]
        let bench_sql_at = self
            .bench
            .as_ref()
            .and_then(|r| r.sql.as_ref())
            .and_then(|p| p.deadline);
        let bench_workspace_at = self
            .bench
            .as_ref()
            .and_then(|r| r.workspace.as_ref())
            .and_then(|p| p.deadline);
        let bench_project_at = self
            .bench
            .as_ref()
            .and_then(|r| r.project.as_ref())
            .and_then(|p| p.deadline);
        let bench_api_at = self
            .bench
            .as_ref()
            .and_then(|r| r.api.as_ref())
            .and_then(|a| a.deadline);
        let perf_at = self
            .bench
            .as_ref()
            .and_then(|r| r.perf.as_ref())
            .and_then(bench_perf::PerfRun::deadline);
        let bench_scm_at = self
            .bench
            .as_ref()
            .and_then(|r| r.scm.as_ref())
            .and_then(bench_scm::ScmRun::deadline);
        let bench_interact_at = self
            .bench
            .as_ref()
            .and_then(|r| r.interact.as_ref())
            .and_then(bench_interact::InteractRun::deadline);
        let typing_at = self
            .bench
            .as_ref()
            .and_then(|r| r.typing.as_ref())
            .and_then(|t| t.deadline);
        // Once the sidebar collapse/expand animation finishes, resize PTYs once
        // instead of spamming SIGWINCH on every intermediate frame.
        if self.panel_resizing.is_none()
            && self.sidebar_resize_pending
            && !self
                .ui_state
                .anims
                .is_key_active(AnimKey::SidebarWidth, now)
            && !self
                .ui_state
                .anims
                .is_key_active(AnimKey::DockRightWidth, now)
        {
            let ed_h = self.renderer.as_ref().map_or(0.0, |r| {
                let eff = self.interface_scale() * r.scale();
                self.active_editor_height_px(self.active_input_mode(), r.cell().height, eff)
            });
            let dock = self.renderer.as_ref().map_or((0.0, 0.0), |r| {
                let eff = self.interface_scale() * r.scale();
                self.dock_px(r.surface_size()[0], eff, now)
            });
            let insets = self.renderer.as_ref().map(|r| {
                let [w, h] = r.surface_size();
                self.pane_insets(
                    self.interface_scale(),
                    r.scale(),
                    w,
                    h,
                    dock,
                    ed_h,
                    self.dock_right_logical,
                )
            });
            if let (Some(renderer), Some(insets)) = (&mut self.renderer, insets) {
                renderer.set_insets(insets);
            }
            if let Some(size) = self.window.as_ref().map(|w| w.inner_size()) {
                self.resize_session(size);
            }
            self.sidebar_resize_pending = false;
            self.schedule_redraw();
        }
        let tab_expired = self
            .tabs
            .active_mut()
            .is_some_and(|tab| tab.bell.expire(now));
        if tab_expired | self.toasts.expire(now) {
            self.schedule_redraw();
        }
        // Wake for a deferred redraw, the next cursor blink phase, UI
        // animations/tooltips/toasts, or scrollbar hiding; with none, sleep
        // until the next event.
        let blink_at = self.renderer.as_ref().and_then(Renderer::next_blink);
        // Frame-driven deadlines evaluate state at `now`, while pacing active
        // animations against the last presented frame so wakeups don't drift.
        let shown = self.last_frame.unwrap_or(now);
        let ui_at = self
            .ui_state
            .next_frame_at(now, self.frame_interval)
            .map(
                |at| match self.ui_state.anims.pace(now, self.frame_interval) {
                    Some(pace) => (shown + pace).min(at),
                    None => at,
                },
            );
        let toast_anim_at = self
            .toasts
            .is_animating(now)
            .then_some(shown + anim::pace(MotionKind::Fade, self.frame_interval));
        // config.json page: validate 150 ms after the last edit.
        let mut validate_at = None;
        if let Some(json) = self.settings_ui.as_mut().and_then(|s| s.json.as_mut()) {
            if let Some((seq, text)) = json.take_validation(now)
                && let Some(worker) = &self.settings_worker
            {
                worker.send(SettingsJob::Validate { seq, text });
            }
            validate_at = json.validate_at;
        }
        let bell_at = self.tabs.active().and_then(|tab| tab.bell.hide_at());
        // The Git Output window follows the log; spinners turn while
        // ScmWorker runs something (SPEC 17).
        self.sync_git_output();
        let decoding = self.media_tick();
        let animation_at = self.media_animate(now);
        let drawing_at = self.media_draw(now);
        self.release_project_search();
        let spinner_at = (decoding || self.scm_spins() || self.project_search_running())
            .then_some(shown + scm_ui::SPINNER_FRAME);
        let auto_fetch_at = self.auto_fetch_tick(now);
        let files_drag_at = self.files_drag_tick(now);
        let editor_timers_at = self.editor_timers_tick(now);
        let autoscroll_at = self.viewer_autoscroll_tick(now);
        let api_at = self.api_tick(now);
        #[cfg(feature = "sql")]
        let sql_at = self.sql_tick(now);
        #[cfg(not(feature = "sql"))]
        let sql_at: Option<Instant> = None;
        // The copy check mark goes back with one wakeup, no frames between.
        let copy_at = self.copied_feedback.map(|(_, at)| at + COPY_FEEDBACK);
        let session_at = self.flush_session_meta(now);
        let shutdown_at = self.shutdown_tick(now, event_loop);
        let background_at = self.background_close_tick(now);
        let ssh_stop_at = self.ssh_stop_tick(now);
        let usage_at = self.extensions_usage_tick(now);
        let scrollbar_at = self.scrollbars.next_hide(now);
        self.run_pending_detach(event_loop);
        let detached_at = self.detached_tick(now);
        let gutter_resize_at = self.flush_gutter_resize(now);
        let remote_at = self.remote_tick(now);
        let tasks_at = self.tick_tasks(now);
        let alerts_at = self.tick_alerts(now);
        let ports_at = self.tick_ports(now);
        let bench_remote_at = self.bench_remote_tick(now, event_loop);
        let next = [
            self.redraw_at,
            blink_at,
            ui_at,
            toast_anim_at,
            self.toasts.next_expiry(),
            scrollbar_at,
            bell_at,
            copy_at,
            typing_at,
            spinner_at,
            animation_at,
            drawing_at,
            tasks_at,
        ]
        .into_iter()
        .flatten()
        .min();
        // What each of them changes; the redraw put off said it already.
        let due = |at: Option<Instant>| at.is_some_and(|at| Instant::now() >= at);
        let moving = self.moving(now);
        let mut changed = moving;
        for (at, dirty) in [
            (blink_at, Surface::Pane.into()),
            (scrollbar_at, Surface::Pane.into()),
            (animation_at, Dirty::PANES),
            (spinner_at, self.spinner_surfaces(decoding)),
            // A tooltip, or what `moving` has.
            (ui_at.filter(|_| moving == Dirty::NONE), Dirty::ALL),
            (toast_anim_at, Dirty::ALL),
            (self.toasts.next_expiry(), Dirty::ALL),
            (bell_at, Dirty::ALL),
            (copy_at, Dirty::ALL),
            (typing_at, Dirty::ALL),
            (drawing_at, Dirty::ALL),
            (tasks_at, Dirty::ALL),
        ] {
            if due(at) {
                changed |= dirty;
            }
        }
        // GTK's loop for the browser's webview (Linux): a wakeup without a
        // frame.
        let pump_at = match self.browser_pump_at {
            Some(at) if now >= at => self.browser_pump(now),
            other => other,
        };
        let wait = |at: Option<Instant>| match at {
            Some(at) => ControlFlow::WaitUntil(at),
            None => ControlFlow::Wait,
        };
        // Non-visual timers (the Project tab's ports, detached windows, `--bench perf`, session meta,
        // auto-fetch, settings validation, editor/files timers, shutdown) wake
        // the loop without forcing a redraw unless their tick schedules one.
        let pump_at = [
            pump_at,
            ports_at,
            detached_at,
            perf_at,
            bench_api_at,
            bench_project_at,
            bench_workspace_at,
            bench_sql_at,
            bench_ssh_at,
            bench_extensions_at,
            bench_interact_at,
            bench_scm_at,
            gutter_resize_at,
            remote_at,
            bench_remote_at,
            session_at,
            auto_fetch_at,
            validate_at,
            editor_timers_at,
            autoscroll_at,
            alerts_at,
            api_at,
            sql_at,
            files_drag_at,
            background_at,
            ssh_stop_at,
            usage_at,
            shutdown_at,
        ]
        .into_iter()
        .flatten()
        .min();
        match next {
            Some(at) if Instant::now() >= at => {
                self.redraw_at = None;
                self.reuse.ask(changed);
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
                event_loop.set_control_flow(wait(pump_at));
            }
            Some(at) => event_loop.set_control_flow(wait(Some(pump_at.map_or(at, |p| p.min(at))))),
            None => event_loop.set_control_flow(wait(pump_at)),
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if self.bench_ignores_pointer()
            && matches!(
                event,
                WindowEvent::CursorMoved { .. }
                    | WindowEvent::CursorLeft { .. }
                    | WindowEvent::MouseInput { .. }
                    | WindowEvent::MouseWheel { .. }
            )
        {
            return;
        }
        // A window of its own (v0.19.0) handles its events in its context.
        if self.solo.is_none() && self.window.as_ref().is_some_and(|w| w.id() != id) {
            if let Some(index) = self.detached_index(id) {
                self.detached_event(index, event_loop, event);
            }
            return;
        }
        if self.solo.is_some() {
            self.handle_window_event(event_loop, event);
            return;
        }
        self.input_in(None, &event);
        if self.main_render_gen != self.render_gen {
            // A zoom or theme change made in a detached window.
            self.main_render_gen = self.render_gen;
            self.catch_up_renderer();
        }
        if matches!(event, WindowEvent::RedrawRequested) && self.prompt_ctx.is_some() {
            // A detached window's prompt is not drawn here.
            let prompt = std::mem::replace(&mut self.prompt, Prompt::None);
            let completion = self.completion.take();
            self.handle_window_event(event_loop, event);
            if matches!(self.prompt, Prompt::None) {
                self.prompt = prompt;
            }
            if self.completion.is_none() {
                self.completion = completion;
            }
            return;
        }
        let input = matches!(
            event,
            WindowEvent::KeyboardInput { .. } | WindowEvent::MouseInput { .. }
        );
        self.handle_window_event(event_loop, event);
        // A session with a window of its own chosen here (the sessions
        // list, the next-tab shortcut): its window comes to the front.
        if input
            && let Some(active) = self.tabs.active_id()
            && let Some(index) = self.detached_of(detach_ui::DetachKind::Tab(active))
        {
            self.detached[index].focus();
            self.fix_main_active();
        }
        self.run_pending_detach(event_loop);
    }
}

/// Detects every profile (WSL needs `wsl.exe -l -q`, hundreds of ms) on the
/// `profile-detect` thread, so the first frame never waits for it. Only the
/// detected profiles are kept: `App::merged_profiles` merges them with the
/// current config, so later edits apply at once.
fn spawn_profile_detection() -> Arc<Mutex<Option<Vec<Profile>>>> {
    let slot = Arc::new(Mutex::new(None));
    let filled = Arc::clone(&slot);
    let spawned = std::thread::Builder::new()
        .name("profile-detect".into())
        .spawn(move || {
            let started = Instant::now();
            let profiles = detect_all();
            log::debug!(
                "profile-detect: {} profiles in {:?}: {:?}",
                profiles.len(),
                started.elapsed(),
                profiles.iter().map(|p| p.name.as_str()).collect::<Vec<_>>()
            );
            *filled
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(profiles);
        });
    if let Err(err) = spawned {
        log::warn!("profile-detect thread failed to start: {err}");
    }
    slot
}

/// Logs the last command record at `debug`. Nothing consumes the command
/// log yet (SPEC 06 and 08 will).
fn log_command_log(session: &TermSession) {
    if !log::log_enabled!(log::Level::Debug) {
        return;
    }
    let cwd = session.cwd();
    let log = session
        .command_log()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(record) = log.records().back() else {
        log::debug!("command log: cwd {cwd:?}, no records");
        return;
    };
    log::debug!(
        "command log: #{} {:?} {:?} exit {:?} in {:?} (started {:?}, finished {:?}),          cwd {:?}, lines {:?}{}; now cwd {:?}, integrated {}, {} records",
        record.id,
        record.command,
        record.state,
        record.exit_code,
        record.duration,
        record.started_at,
        record.finished_at,
        record.cwd,
        record.lines,
        if log.is_evicted(record.lines.prompt) {
            " (evicted)"
        } else {
            ""
        },
        cwd,
        log.is_integrated(),
        log.records().len(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_stage_that_takes_an_event_stops_it() {
        let mut offered = Vec::new();
        App::run_stages(&[("a", 1), ("b", 2), ("c", 3)], |stage| {
            offered.push(stage);
            stage == 2
        });
        assert_eq!(offered, [1, 2]);
    }
}
