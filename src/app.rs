//! Application state and winit event handling.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{KeyEvent, Modifiers, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::{Key, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::{CursorIcon, Window, WindowId};

use crate::app_state::AppState;
use crate::bench::{self};
use crate::key_select::KeySelection;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::TermMode;

use crate::bindings::{self, Action, Platform};
use crate::blocks::render::{
    BlocksRenderContext, format_duration, render_blocks_sticky, render_blocks_surfaces,
};
use crate::blocks::{
    BlockId, BlockMetrics, InputMode, abs_line_to_grid_line, compute_input_mode,
    detect_banner_lines,
};
use crate::clipboard::{ClipboardKind, ClipboardWorker, PasteTarget};
use crate::config::theme;
use crate::config::{Decorations, LayoutMode, Settings};
use crate::editor::highlight::CommandIndex;
use crate::editor::render::{EditorRenderContext, compute_editor_height_px, render_editor};
use crate::editor::{format_for_pty, guard_after_resize};
use crate::event::{TabId, UserEvent};
use crate::git::GitWorker;
use crate::history::stats::{ActiveTimer, Stats};
use crate::history::store::{HistoryStore, StoreEvent};
use crate::history::{FinishedCommand, History, unix_secs};
use crate::input::{Mods, focus_report};
use crate::links::Link;
use crate::pointer::{MULTI_CLICK_MS, PointerState};
use crate::renderer::{
    FontParams, Highlights, ProjectedRow, RenderError, Renderer, ViewportInsets,
};
use crate::scm::ScmWorker;
use crate::scroll::WheelAccel;
use crate::session::{Launch, TermSession, TermSize};
use crate::shell::detect::RealSystem;
use crate::shell::integration::{build_command, new_nonce};
use crate::shell::profiles::{Profile, detect_all, merge, resolve_startup};
use crate::shell::record::{AbsLine, CommandState};
use crate::suggest::SuggestionEngine;
use crate::tabs::{Tab, TabActivity, TabManager};
use crate::ui::anim::{self, AnimKey};
use crate::ui::chrome::{self, ChromeHit, WindowButton};
use crate::ui::completion_popup::{CompletionPopup, render_completion_popup};
use crate::ui::design;
use crate::ui::history_search::{HistorySearchState, render_history_search};
use crate::ui::icons::Icon;
use crate::ui::layout::Rect;
use crate::ui::motion::{OverlayKind, OverlayMotion};
use crate::ui::palette::{
    self, FilesCommand, PaletteButton, PaletteEntry, PaletteKind, PaletteMode, PaletteState,
};
use crate::ui::primitives::UiDrawList;
use crate::ui::profile_menu::{self, ProfileMenuState};
use crate::ui::scm::ScmView;
use crate::ui::scrollbars::{ScrollTarget, Scrollbars, row_metrics};
use crate::ui::settings::fields::SettingsPage;
use crate::ui::settings::worker::SettingsJob;
use crate::ui::settings::worker::SettingsWorker;
use crate::ui::settings::{PageContext, SettingsState, render_settings};
use crate::ui::sidebar::{self, SidebarParams, SidebarSection, SidebarState, SidebarTabItem};
use crate::ui::state::{FADE_ANIM_DURATION, UiState, WidgetId};

mod actions;
mod ai_ui;
mod api_ui;
mod app_menu;
mod bench_api_ui;
mod bench_remote_ui;
mod bench_run;
mod bench_ssh_ui;
mod bench_typing;
mod keys_ui;
mod pointer_ui;
mod settings_text_ui;
mod settings_ui;
#[cfg(feature = "sql")]
mod sql_ui;
mod user_events;
pub use api_ui::PaletteApi;
#[cfg(feature = "sql")]
pub use sql_ui::PaletteSql;
mod bench_files;
mod bench_perf;
mod bench_project_ui;
#[cfg(feature = "sql")]
mod bench_sql_ui;
mod bench_workspace_ui;
mod browser_ui;
mod detach_ui;
mod diff_ui;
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
mod scm_ui;
mod search_ui;
mod session_ui;
mod shutdown_ui;
mod ssh_ui;
mod tabs_ui;
mod tools_ui;
mod update_ui;
mod utility_ui;
mod viewer_ui;
use crate::ui::stats::{StatsData, StatsPanelState, render_stats_panel};
use crate::ui::statusbar;
use crate::ui::text::TextCache;
use crate::ui::toast::{ToastKind, ToastManager, render_toasts};
use crate::ui::topbar::{self, TabBarLayout, TabItem, TopbarParams, WindowButtons};
use crate::ui::welcome::{WelcomeState, render_welcome};
use crate::ui::widgets::{Painter, ScrollMetrics};
pub use bench_run::BenchRun;
use bench_run::TYPING_EDITOR_TIMEOUT;
use bench_run::TYPING_KEY_GAP;
use bench_run::TypingPhase;
use bench_run::TypingRun;
use keys_ui::SearchStep;
use keys_ui::search_bar;
use pointer_ui::open_link;
use settings_ui::apply_ui_globals;

const APP_NAME: &str = "xlr8";
const DEFAULT_SIZE: LogicalSize<u32> = LogicalSize::new(1024, 640);

/// Refresh rate assumed when the monitor does not report one.
const DEFAULT_REFRESH_MILLIHERTZ: u32 = 60_000;

pub struct App {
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
    /// Operations sent to `scm-worker` and not answered yet.
    scm_pending: Vec<scm_ui::PendingScm>,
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
    /// The hunk to stage once its diff is back (SPEC 40).
    hunk_to_stage: Option<diff_ui::HunkAt>,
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
    /// `browser.detect_ports`, shared with every reader's detection.
    ports_enabled: Arc<std::sync::atomic::AtomicBool>,
    /// Sessions of tabs closed while busy, being stopped (SPEC 14).
    background_close: crate::shutdown::BackgroundClose<TermSession>,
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
/// Maximum time a pending `Tab` completion waits for `suggest-worker` before
/// being discarded (SPEC 20).
const PENDING_TAB_TIMEOUT: Duration = Duration::from_secs(2);

/// Cached static tooltip labels for the top-bar navigation buttons, rebuilt
/// only when `config.keybindings` changes.
struct NavTooltips {
    app_menu: String,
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
    ) -> Self {
        let (restored_session, restore_notice) = startup_session;
        apply_ui_globals(&settings.config);
        let detect_ports = settings.config.browser.detect_ports;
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
        let mut dock = match saved_layout {
            Some(l) => l.dock.clone().map_or_else(
                || crate::ui::dock::DockLayout::new(l.sidebar_open, l.sidebar_width),
                |mut d| {
                    d.normalize();
                    d
                },
            ),
            None => crate::ui::dock::DockLayout::new(
                settings.config.layout.sidebar_open,
                settings.config.layout.sidebar_width,
            )
            .with_tools_width(settings.config.layout.tools_width),
        };
        let sidebar_section = saved_layout.map(|l| l.sidebar_section).unwrap_or_default();
        let expanded_roots = saved_layout.map(|l| l.expanded.clone()).unwrap_or_default();
        // The browser panel and the floating explorer (SPEC 14).
        let mut browser = crate::browser::BrowserPanel::default();
        let mut explorer = (crate::ui::float::PanelMode::Docked, None, false);
        if let Some(l) = saved_layout
            && bench.is_none()
        {
            let b = &l.browser;
            browser.open = b.open && settings.config.browser.embedded;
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
        let dock_right_logical = 0.0;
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
            let sides = settings.config.layout.panels;
            dock.set_side(SidebarSection::Sessions, sides.sessions.into());
            dock.set_side(SidebarSection::Files, tools_side(sides, tools_tab).into());
        }
        let mut ui_state = UiState::new();
        ui_state.anims.set_mode(settings.config.ui.animations);
        let now = Instant::now();
        let sessions_open = dock.is_open(SidebarSection::Sessions);
        let initial_tabs_visible =
            layout_mode == LayoutMode::Tabs || (layout_mode == LayoutMode::Both && !sessions_open);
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
            window: None,
            renderer: None,
            tabs: TabManager::new(),
            clipboard: ClipboardWorker::spawn(proxy.clone()),
            git_worker: GitWorker::spawn(proxy.clone()),
            scm_worker: ScmWorker::spawn(proxy.clone()),
            scm_pending: Vec::new(),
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
            hunk_to_stage: None,
            shutdown: crate::shutdown::ShutdownState::Running,
            closing_records: std::collections::HashSet::new(),
            background_close: crate::shutdown::BackgroundClose::default(),
            port_prober: None,
            browser,
            web: None,
            live_preview: None,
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
            update: update_ui::UpdateState::default(),
            remote_generation: 0,
            solo: None,
            prompt_ctx: None,
            pending_detach: Vec::new(),
            render_gen: 0,
            main_render_gen: 0,
            usage_monitor,
            app_usage: None,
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

    /// The session zoom as a factor of `font.size` (`1.0` without zoom).
    fn zoom_factor(&self) -> f32 {
        zoom_factor(self.settings.config.font.size, self.font_zoom)
    }

    /// Applies `appearance.opacity` and `appearance.backdrop` to every window.
    fn sync_transparency(&mut self) {
        let opacity = self.settings.config.appearance.opacity;
        let mut used = opacity;
        if let Some(renderer) = &mut self.renderer {
            used = renderer.set_opacity(opacity);
        }
        if used > opacity {
            log::warn!("appearance.opacity: the GPU driver cannot composite the window");
        }
        crate::ui::design::set_window_opacity(used);
        if let Some(window) = &self.window {
            self.style_window(window, used < 1.0);
        }
        let mut detached = std::mem::take(&mut self.detached);
        for d in &mut detached {
            if let Some((window, renderer)) = d.window_and_renderer() {
                renderer.set_opacity(opacity);
                self.style_window(window, used < 1.0);
            }
        }
        self.detached = detached;
        self.schedule_redraw();
    }

    /// What the system draws behind a `translucent` window.
    fn style_window(&self, window: &Window, translucent: bool) {
        let backdrop = self.settings.config.appearance.backdrop;
        #[cfg(windows)]
        {
            let dark = self.settings.theme.variant == crate::config::theme::Variant::Dark;
            chrome::win::set_translucent(window, translucent, backdrop, dark);
        }
        #[cfg(not(windows))]
        {
            window.set_transparent(translucent);
            let blur = backdrop != crate::config::appearance::Backdrop::None;
            window.set_blur(translucent && blur);
        }
    }

    /// Whether the horizontal tab bar should be visible under the current
    /// layout mode and the Sessions panel's state.
    fn show_tabs(&self) -> bool {
        self.layout_mode == LayoutMode::Tabs
            || (self.layout_mode == LayoutMode::Both
                && !self.dock.is_open(SidebarSection::Sessions))
    }

    /// Whether a side panel may show at all: Sessions not in
    /// `layout.mode: "tabs"` (the top tabs list the sessions), Files and
    /// Changes not while they float.
    fn dock_shown(&self, section: SidebarSection) -> bool {
        match section {
            SidebarSection::Sessions => self.layout_mode != LayoutMode::Tabs,
            SidebarSection::Files | SidebarSection::Changes => {
                self.explorer_mode == crate::ui::float::PanelMode::Docked && !self.tools_detached()
            }
        }
    }

    /// Whether `section`'s docked panel is on screen.
    fn panel_visible(&self, section: SidebarSection) -> bool {
        self.dock.is_open(section) && self.dock_shown(section)
    }

    /// Target logical width of the panels of `side`.
    fn dock_target_logical(
        &self,
        side: crate::ui::dock::DockSide,
        surface_w: u32,
        eff_scale: f32,
    ) -> f32 {
        let window_w = surface_w as f32 / eff_scale.max(0.1);
        self.dock.side_width(side, window_w, |s| self.dock_shown(s))
    }

    /// Animated physical widths of the left and right panels at `now`.
    fn dock_px(&self, surface_w: u32, eff_scale: f32, now: Instant) -> (f32, f32) {
        use crate::ui::dock::DockSide;
        // A detached window has no side panels; the tools panel's window is
        // its panel.
        match self.solo {
            Some(detach_ui::DetachKind::Tools) => return (0.0, surface_w as f32),
            Some(detach_ui::DetachKind::Tab(_)) => return (0.0, 0.0),
            None => {}
        }
        let px = |key, side| {
            let target = self.dock_target_logical(side, surface_w, eff_scale);
            (self.ui_state.anims.value(key, target, now) * eff_scale)
                .round()
                .max(0.0)
        };
        (
            px(AnimKey::SidebarWidth, DockSide::Left),
            px(AnimKey::DockRightWidth, DockSide::Right),
        )
    }

    /// The panels' widths at once for a new window size or scale (unless
    /// they are sliding), in physical pixels.
    fn snap_dock(&mut self, surface_w: u32, eff_scale: f32, now: Instant) -> (f32, f32) {
        for (key, side) in [
            (AnimKey::SidebarWidth, crate::ui::dock::DockSide::Left),
            (AnimKey::DockRightWidth, crate::ui::dock::DockSide::Right),
        ] {
            if !self.ui_state.anims.is_key_active(key, now) {
                let target = self.dock_target_logical(side, surface_w, eff_scale);
                self.ui_state.anims.set_immediate(key, target, now);
            }
        }
        self.dock_px(surface_w, eff_scale, now)
    }

    /// Retargets the horizontal tab bar opacity and the panels' widths to
    /// match the current layout state.
    fn sync_layout_anims(&mut self) {
        use crate::ui::dock::DockSide;
        let now = Instant::now();
        let tab_target = if self.show_tabs() { 1.0 } else { 0.0 };
        self.ui_state
            .anims
            .set_target(AnimKey::TabBarOpacity, tab_target, FADE_ANIM_DURATION, now);
        let (surface_w, eff_scale) = self.renderer.as_ref().map_or((1024, 1.0), |r| {
            (
                r.surface_size()[0],
                self.settings.config.ui_scale
                    * zoom_factor(self.settings.config.font.size, self.font_zoom)
                    * r.scale(),
            )
        });
        for (key, side) in [
            (AnimKey::SidebarWidth, DockSide::Left),
            (AnimKey::DockRightWidth, DockSide::Right),
        ] {
            let target = self.dock_target_logical(side, surface_w, eff_scale);
            self.ui_state
                .anims
                .set_target(key, target, FADE_ANIM_DURATION, now);
        }
        self.sidebar_resize_pending = true;
        self.session_meta_dirty = true;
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
        let initial = tab.display_title(self.home_dir.as_deref());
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
            disconnected: false,
        }
    }

    /// Spawns a new tab asynchronously on the `tab-spawn` thread, inheriting
    /// the active tab's cwd when `profile` does not define one.
    fn spawn_tab(&mut self, profile: Profile) {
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
    }

    /// Resolves the default profile from `config.json`.
    fn default_profile(&self) -> Profile {
        resolve_startup(None, &self.settings.config, &mut Vec::new())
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
        Some(merge(
            detected,
            &self.settings.config.profiles,
            self.home_dir.as_deref(),
            &mut Vec::new(),
        ))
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
        crate::ssh::spawn_scan(
            self.settings.config.ssh.clone(),
            self.home_dir.clone(),
            self.proxy.clone(),
        );
    }

    fn on_ssh_config(&mut self, scan: crate::ssh::config_file::SshScan) {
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

    /// Synchronizes the OS window title with the active tab's OSC title.
    fn sync_window_title(&mut self) {
        let title = self
            .active_tab()
            .and_then(|t| t.osc_title.as_deref())
            .map_or(APP_NAME, window_title)
            .to_owned();
        self.set_title(&title);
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
        if !matches!(self.prompt, Prompt::None | Prompt::Stats(_)) {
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

    /// Closes `id`, kills its child process immediately, and exits the event
    /// loop if it was the last tab.
    fn close_tab(&mut self, id: TabId, event_loop: &ActiveEventLoop) {
        let index = self.tabs.index_of(id).unwrap_or_default();
        let Some((mut tab, mut active_changed)) = self.tabs.close(id) else {
            return;
        };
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
        let profile = resolve_startup(
            self.requested_profile.as_deref(),
            &self.settings.config,
            &mut warnings,
        );
        for warning in &warnings {
            log::warn!("profile: {warning}");
        }
        let notice = warnings.first().map(ToString::to_string);
        let launch = self.build_launch(&profile, None);
        (launch, notice, profile)
    }

    /// Physical pixel insets reserved for the top bar, the side panels
    /// (`dock` = left and right panels, physical), the docked browser, the
    /// status line and the built-in input editor, clamped so the terminal
    /// viewport keeps at least 1×1 px.
    #[allow(clippy::too_many_arguments)]
    fn chrome_insets(
        ui_scale: f32,
        window_scale: f32,
        surface_w: u32,
        surface_h: u32,
        dock: (f32, f32),
        editor_height_px: f32,
        dock_right_logical: f32,
        bars: bool,
    ) -> ViewportInsets {
        let eff = ui_scale * window_scale;
        // A detached window (v0.19.0) has its own title bar, as high as the
        // top bar, and no status line or docked browser.
        let (top, bottom) = if bars {
            (
                topbar::height_px(eff),
                statusbar::height_px(eff) + editor_height_px.max(0.0),
            )
        } else {
            (topbar::height_px(eff), editor_height_px.max(0.0))
        };
        let dock_right_logical = if bars { dock_right_logical } else { 0.0 };
        let max_h = (surface_h as f32 - 1.0).max(0.0);
        let top_clamped = top.min(max_h);
        let bottom_clamped = bottom.min((max_h - top_clamped).max(0.0));
        let max_w = (surface_w as f32 - 1.0).max(0.0);
        let left_clamped = dock.0.clamp(0.0, max_w);
        let panels_right = dock.1.clamp(0.0, (max_w - left_clamped).max(0.0));
        // The docked browser (SPEC 14), inside the right panels: clamped so
        // the terminal keeps its minimum width.
        let browser = if dock_right_logical > 0.0 && eff > 0.0 {
            let logical = crate::browser::clamp_dock_width(
                dock_right_logical,
                (surface_w as f32 - left_clamped - panels_right) / eff,
            );
            (logical * eff).round()
        } else {
            0.0
        };
        let right = panels_right + browser;
        let right_clamped = right.clamp(0.0, (max_w - left_clamped).max(0.0));
        ViewportInsets {
            left: left_clamped,
            top: top_clamped,
            bottom: bottom_clamped,
            right: right_clamped,
        }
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

    /// Dynamic physical pixel height of the input editor panel for `mode` (`0` in
    /// `DirectTui` and `Classic`).
    fn active_editor_height_px(&self, mode: InputMode, cell_h: f32, ui_scale: f32) -> f32 {
        match mode {
            InputMode::Editor => {
                let lines = self.tabs.active().map_or(1, |t| t.editor.line_count());
                compute_editor_height_px(
                    lines,
                    self.settings.config.editor.max_height_lines,
                    cell_h,
                    ui_scale,
                    false,
                )
            }
            InputMode::DirectCommand => compute_editor_height_px(1, 1, cell_h, ui_scale, true),
            InputMode::DirectTui | InputMode::Classic => 0.0,
        }
    }

    /// Physical pixel rectangle of the block viewport area.
    fn block_viewport_rect(&self) -> Rect {
        let Some(renderer) = &self.renderer else {
            return Rect::default();
        };
        let [w, h] = renderer.surface_size();
        let insets = renderer.insets();
        Rect::new(
            insets.left,
            insets.top,
            (w as f32 - insets.left - insets.right).max(0.0),
            (h as f32 - insets.top - insets.bottom).max(0.0),
        )
    }

    /// Whether physical coordinate `(x, y)` lies inside the chrome bars or
    /// sidebar.
    fn in_chrome_bars(&self, x: f32, y: f32) -> bool {
        let Some(renderer) = &self.renderer else {
            return false;
        };
        let insets = renderer.insets();
        let [w, h] = renderer.surface_size();
        x < insets.left
            || y < insets.top
            || (insets.bottom > 0.0 && y >= h as f32 - insets.bottom)
            || (insets.right > 0.0 && x >= w as f32 - insets.right)
    }

    /// Whether xlr8 draws the window's title bar: Windows and Linux with
    /// `window.decorations: "custom"`, unless it failed in this session.
    fn custom_chrome(&self) -> bool {
        cfg!(not(target_os = "macos"))
            && self.settings.config.window.decorations == Decorations::Custom
            && !self.chrome_fallback
    }

    /// Window buttons of the custom title bar this frame.
    fn window_buttons_state(&self) -> Option<WindowButtons> {
        if !self.custom_chrome() {
            return None;
        }
        let maximized = self.window.as_ref().is_some_and(|w| w.is_maximized());
        #[cfg(windows)]
        let max_hovered = self.snap.as_ref().is_some_and(|s| s.hovered());
        #[cfg(not(windows))]
        let max_hovered = false;
        Some(WindowButtons {
            maximized,
            max_hovered,
        })
    }

    /// Applies `window.decorations` (or the fallback) to every window.
    fn apply_decorations(&mut self) {
        let custom = self.custom_chrome();
        if let Some(window) = &self.window {
            window.set_decorations(!custom);
        }
        #[cfg(windows)]
        if let Some(snap) = &self.snap {
            snap.set_enabled(custom);
        }
        for d in &self.detached {
            d.set_custom_chrome(custom);
        }
        self.last_titlebar_click = None;
        self.schedule_redraw();
    }

    /// The compositor refused a move or resize: native decorations for the
    /// rest of the session, with a warning in the log and one toast.
    fn chrome_failed(&mut self, what: &str, err: &dyn std::fmt::Display) {
        log::warn!("chrome: {what} failed ({err}); using the system title bar");
        if self.chrome_fallback {
            return;
        }
        self.chrome_fallback = true;
        self.apply_decorations();
        self.push_toast(
            ToastKind::Warning,
            "This desktop cannot move a window with a custom title bar; using the system one"
                .to_owned(),
        );
    }

    /// Whether `pos` is on a resize handle (a side panel's edge, the docked
    /// browser's, a gutter between terminals, the commit graph's): they
    /// take the pointer before the scrollbars that share their edge.
    fn resize_handle_at(&self, pos: [f32; 2]) -> bool {
        self.ui_state
            .hit_test(pos[0], pos[1])
            .is_some_and(|h| h.id.is_resize_handle())
    }

    /// What a point is for the custom decorations (`None` without them).
    fn chrome_hit(&self, pos: [f32; 2]) -> ChromeHit {
        if !self.custom_chrome() {
            return ChromeHit::None;
        }
        let (Some(window), Some(renderer)) = (&self.window, &self.renderer) else {
            return ChromeHit::None;
        };
        let [w, h] = renderer.surface_size();
        let full = Rect::new(0.0, 0.0, w as f32, h as f32);
        // The title bar only: the renderer's insets are the focused
        // terminal's content, whose top sits below its window header, and
        // would stretch the window buttons over whatever is below the bar
        // (the Settings close button closed the app).
        let top = topbar::height_px(self.effective_ui_scale()).min(h as f32);
        let bar = Rect::new(0.0, 0.0, w as f32, top);
        chrome::hit_test((pos[0], pos[1]), full, bar, window.is_maximized())
    }

    /// Minimize, maximize/restore or close from the custom title bar.
    fn window_button(&mut self, button: WindowButton, event_loop: &ActiveEventLoop) {
        let Some(window) = &self.window else {
            return;
        };
        match button {
            WindowButton::Minimize => window.set_minimized(true),
            WindowButton::MaximizeRestore => window.set_maximized(!window.is_maximized()),
            // A window of its own docks back: nothing is lost.
            WindowButton::Close => match self.solo {
                Some(kind) => self.request_detach(kind),
                None => self.request_close(event_loop),
            },
        }
    }

    /// Left press on the custom title bar where no widget is, or on a resize
    /// border: moves, maximizes/restores (double click) or resizes the
    /// window. Returns whether the press was taken.
    fn chrome_press(&mut self, hit: ChromeHit, now: Instant) -> bool {
        let Some(window) = self.window.clone() else {
            return false;
        };
        match hit {
            ChromeHit::Resize(dir) => {
                if let Err(err) = window.drag_resize_window(dir) {
                    self.chrome_failed("resizing", &err);
                }
                true
            }
            ChromeHit::Drag => {
                let double = self.last_titlebar_click.is_some_and(|t| {
                    now.saturating_duration_since(t) < Duration::from_millis(MULTI_CLICK_MS)
                });
                if double {
                    self.last_titlebar_click = None;
                    window.set_maximized(!window.is_maximized());
                } else {
                    self.last_titlebar_click = Some(now);
                    if let Err(err) = window.drag_window() {
                        self.chrome_failed("moving", &err);
                    }
                }
                true
            }
            _ => false,
        }
    }

    /// Resizes every tab's terminal grid and PTY to fit `size` physical pixels
    /// with the current cell metrics. Zero sizes (minimized window) are ignored.
    fn resize_session(&mut self, size: PhysicalSize<u32>) {
        // The cell under the pointer belongs to the old grid.
        self.pointer.cell = None;
        if size.width > 0 && size.height > 0 {
            self.resize_panes(size.width, size.height);
        }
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
        if self.bench.is_some() {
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
        if self.bench.is_some() {
            return;
        }
        // Refresh the visible SCM panel first so Commit/Push updates land
        // without waiting behind background tabs' git status checks.
        self.request_changes();
        let cwds = self.tabs.tabs().iter().filter_map(|t| t.cwd.clone());
        self.git_worker.request_many(cwds);
    }

    /// Requests a redraw, at most one per refresh interval: immediately if
    /// the last frame is old enough, otherwise deferred to the next slot.
    fn schedule_redraw(&mut self) {
        let Some(window) = &self.window else {
            return;
        };
        match frame_deadline(Instant::now(), self.last_frame, self.frame_interval) {
            None => window.request_redraw(),
            Some(at) => self.redraw_at = Some(self.redraw_at.map_or(at, |t| t.min(at))),
        }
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

    /// Sets the window title, skipping the call when it is unchanged
    /// (prompts may set it on every command).
    fn set_title(&mut self, title: &str) {
        if self.title == title {
            return;
        }
        self.title = title.to_owned();
        if let Some(window) = &self.window {
            window.set_title(title);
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
        let spawned = std::thread::Builder::new()
            .name("ai-usage".to_owned())
            .spawn(move || {
                let stats = crate::history::ai_usage::scan_and_save();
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

/// The modifier that turns links active: Ctrl, or Cmd on macOS.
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

/// Icon of a session: a file or diff window's, else its profile's.
fn tab_icon(tab: &Tab) -> Icon {
    if !tab.is_viewer() {
        statusbar::profile_icon(Some(&tab.profile))
    } else if tab.view.diff().is_some() {
        Icon::GitCompare
    } else {
        Icon::FileCode
    }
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

/// Window title for a title set by the child: an empty one falls back to
/// the app name.
fn window_title(title: &str) -> &str {
    if title.is_empty() { APP_NAME } else { title }
}

/// Frame interval for a monitor refresh rate in millihertz (60 Hz if
/// unknown or zero).
fn refresh_interval(millihertz: Option<u32>) -> Duration {
    let mhz = millihertz
        .filter(|mhz| *mhz > 0)
        .unwrap_or(DEFAULT_REFRESH_MILLIHERTZ);
    Duration::from_secs_f64(1000.0 / f64::from(mhz))
}

/// When the next frame may start: `None` if now, otherwise the instant one
/// `interval` after the last frame.
fn frame_deadline(
    now: Instant,
    last_frame: Option<Instant>,
    interval: Duration,
) -> Option<Instant> {
    last_frame
        .map(|last| last + interval)
        .filter(|deadline| *deadline > now)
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
        let mut renderer = match Renderer::new(
            Arc::clone(&window),
            &self.settings.theme,
            &self.font_params(),
            self.settings.config.padding,
            self.settings.config.gpu.power_preference,
        ) {
            Ok(renderer) => renderer,
            Err(err) => {
                log::error!("failed to initialize GPU renderer: {err}");
                event_loop.exit();
                return;
            }
        };
        let px = window.inner_size();
        let eff_scale = self.settings.config.ui_scale
            * zoom_factor(self.settings.config.font.size, self.font_zoom)
            * renderer.scale();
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
            self.settings.config.ui_scale
                * zoom_factor(self.settings.config.font.size, self.font_zoom),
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
        self.bench_api_tick(now, event_loop);
        self.bench_project_tick(now, event_loop);
        self.bench_workspace_tick(now, event_loop);
        #[cfg(feature = "sql")]
        self.bench_sql_tick(now, event_loop);
        self.bench_ssh_tick(now, event_loop);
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
                let eff = self.settings.config.ui_scale
                    * zoom_factor(self.settings.config.font.size, self.font_zoom)
                    * r.scale();
                self.active_editor_height_px(self.active_input_mode(), r.cell().height, eff)
            });
            let dock = self.renderer.as_ref().map_or((0.0, 0.0), |r| {
                let eff = self.settings.config.ui_scale
                    * zoom_factor(self.settings.config.font.size, self.font_zoom)
                    * r.scale();
                self.dock_px(r.surface_size()[0], eff, now)
            });
            let insets = self.renderer.as_ref().map(|r| {
                let [w, h] = r.surface_size();
                self.pane_insets(
                    self.settings.config.ui_scale
                        * zoom_factor(self.settings.config.font.size, self.font_zoom),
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
            .map(|at| {
                if self.ui_state.anims.is_active(now) {
                    (shown + self.frame_interval).min(at)
                } else {
                    at
                }
            });
        let toast_anim_at = self
            .toasts
            .is_animating(now)
            .then_some(shown + self.frame_interval);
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
        // scm-worker runs something (SPEC 17).
        self.sync_git_output();
        let decoding = self.media_tick();
        let animation_at = self.media_animate(now);
        let drawing_at = self.media_draw(now);
        self.release_project_search();
        let spinner_at =
            (decoding || !self.scm_pending.is_empty() || self.project_search_running())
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
            shutdown_at,
        ]
        .into_iter()
        .flatten()
        .min();
        match next {
            Some(at) if Instant::now() >= at => {
                self.redraw_at = None;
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

impl App {
    /// The events of the window whose context is swapped in.
    fn handle_window_event(&mut self, event_loop: &ActiveEventLoop, event: WindowEvent) {
        // What the saved session holds changes with the window and with
        // what the user does (tabs, sidebar, folders, views: SPEC 14).
        if matches!(
            event,
            WindowEvent::Moved(_)
                | WindowEvent::Resized(_)
                | WindowEvent::ScaleFactorChanged { .. }
                | WindowEvent::KeyboardInput { .. }
                | WindowEvent::MouseInput { .. }
                | WindowEvent::MouseWheel { .. }
        ) {
            self.mark_session_dirty();
        }
        match &event {
            WindowEvent::KeyboardInput { .. }
            | WindowEvent::MouseInput { .. }
            | WindowEvent::MouseWheel { .. }
            | WindowEvent::CursorMoved { .. } => self.note_activity(),
            &WindowEvent::Focused(focused) => {
                self.active_timer.set_focused(focused, Instant::now());
                self.flush_active_time();
            }
            _ => {}
        }
        match event {
            WindowEvent::CloseRequested => self.request_close(event_loop),
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers;
                // Pressing or releasing Ctrl/Cmd with the pointer still.
                self.update_hover_link();
            }
            WindowEvent::Focused(focused) => {
                self.window_focused = focused;
                if !focused {
                    self.pending_tab = None;
                }
                self.clear_attention();
                if let Some(renderer) = &mut self.renderer {
                    renderer.set_focused(focused);
                }
                if let Some(session) = self.active_session() {
                    let focus_in_out = session.mode().contains(TermMode::FOCUS_IN_OUT);
                    if let Some(bytes) = focus_report(focused, focus_in_out) {
                        session.write_remote(bytes);
                    }
                }
                if focused {
                    self.alerts_changed();
                    self.refresh_all_git_statuses();
                }
                self.schedule_redraw();
            }
            WindowEvent::KeyboardInput { event, .. } => self.handle_key(&event, event_loop),
            WindowEvent::MouseWheel { delta, .. } => self.handle_wheel(delta),
            WindowEvent::DroppedFile(path) => self.files_drop_from_system(path),
            WindowEvent::CursorMoved { position, .. } => self.pointer_moved(position),
            WindowEvent::CursorLeft { .. } => {
                let now = Instant::now();
                self.toasts.set_hovered(None, now);
                if self.ui_state.on_cursor_leave(now) | self.hovered_block.take().is_some() {
                    self.schedule_redraw();
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.mouse_input(state, button, event_loop)
            }
            WindowEvent::Resized(size) => {
                let ui_scale = self.settings.config.ui_scale
                    * zoom_factor(self.settings.config.font.size, self.font_zoom);
                let now = Instant::now();
                let win_scale = self.renderer.as_ref().map_or(1.0, Renderer::scale);
                let eff = ui_scale * win_scale;
                let sb_w = self.snap_dock(size.width, eff, now);
                let ed_h = self.renderer.as_ref().map_or(0.0, |r| {
                    self.active_editor_height_px(self.active_input_mode(), r.cell().height, eff)
                });
                let insets = self.pane_insets(
                    ui_scale,
                    win_scale,
                    size.width,
                    size.height,
                    sb_w,
                    ed_h,
                    self.dock_right_logical,
                );
                if let Some(renderer) = &mut self.renderer {
                    renderer.resize(size);
                    renderer.set_insets(insets);
                }
                // Coalesce transient pre-first-frame OS resize events so ConPTY
                // isn't spammed before the initial frame settles (SPEC 20).
                if self.first_frame.is_some() {
                    self.resize_session(size);
                }
                self.schedule_redraw();
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                let new_scale = scale_factor as f32;
                if self
                    .renderer
                    .as_ref()
                    .is_some_and(|r| (r.scale() - new_scale).abs() < f32::EPSILON)
                {
                    return;
                }
                let ui_scale = self.settings.config.ui_scale
                    * zoom_factor(self.settings.config.font.size, self.font_zoom);
                let now = Instant::now();
                if let Some(renderer) = &mut self.renderer {
                    renderer.set_scale(new_scale);
                }
                let (w, h, win_scale) = self.renderer.as_ref().map_or((0, 0, 1.0), |r| {
                    let [w, h] = r.surface_size();
                    (w, h, r.scale())
                });
                let sb_w = self.snap_dock(w, ui_scale * win_scale, now);
                let ed_h = self.renderer.as_ref().map_or(0.0, |r| {
                    self.active_editor_height_px(
                        self.active_input_mode(),
                        r.cell().height,
                        ui_scale * win_scale,
                    )
                });
                let insets = self.pane_insets(
                    ui_scale,
                    win_scale,
                    w,
                    h,
                    sb_w,
                    ed_h,
                    self.dock_right_logical,
                );
                if let Some(renderer) = &mut self.renderer {
                    renderer.set_insets(insets);
                }
                // The cell size changed: refit the grid to the current window.
                // winit sends `Resized` next if the window size changes too.
                if let Some(size) = self.window.as_ref().map(|window| window.inner_size()) {
                    self.resize_session(size);
                }
                self.schedule_redraw();
            }
            WindowEvent::RedrawRequested => {
                // Data of the settings pages, gathered before the renderer
                // is borrowed (nothing when the screen is closed).
                let settings_ctx = if self.settings_ui.is_some() {
                    self.settings_page_context()
                } else {
                    PageContext::default()
                };
                self.last_frame = Some(Instant::now());
                self.redraw_at = None;
                let now = Instant::now();
                if self
                    .bench
                    .as_ref()
                    .is_some_and(BenchRun::times_viewer_frames)
                    && let Some(renderer) = &mut self.renderer
                {
                    renderer.mark_frame_start();
                }
                if let Some((_, at)) = self.copied_feedback
                    && now.saturating_duration_since(at) >= COPY_FEEDBACK
                {
                    self.copied_feedback = None;
                }
                let phone_sized = self.remote_sized_tab();
                let phone_active = phone_sized.is_some() && phone_sized == self.tabs.active_id();
                let remote_name = self.remote_client_name().map(str::to_owned);
                let mode = self.sync_active_input_mode();
                let blocks_active = matches!(mode, InputMode::Editor | InputMode::DirectCommand);
                let window_buttons = self.window_buttons_state();
                let (surface_w, surface_h, win_scale, cell_metrics) = match &self.renderer {
                    Some(r) => {
                        let [w, h] = r.surface_size();
                        (w, h, r.scale(), r.cell())
                    }
                    None => return,
                };
                let ui_scale = self.settings.config.ui_scale
                    * zoom_factor(self.settings.config.font.size, self.font_zoom)
                    * win_scale;
                let sb_w_px = self.dock_px(surface_w, ui_scale, now);
                let editor_h_px = self.active_editor_height_px(mode, cell_metrics.height, ui_scale);
                let statusbar_h_px = statusbar::height_px(ui_scale);
                let insets = self.pane_insets(
                    self.settings.config.ui_scale
                        * zoom_factor(self.settings.config.font.size, self.font_zoom),
                    win_scale,
                    surface_w,
                    surface_h,
                    sb_w_px,
                    editor_h_px,
                    self.dock_right_logical,
                );
                let work_insets = Self::chrome_insets(
                    self.settings.config.ui_scale
                        * zoom_factor(self.settings.config.font.size, self.font_zoom),
                    win_scale,
                    surface_w,
                    surface_h,
                    sb_w_px,
                    0.0,
                    self.dock_right_logical,
                    self.solo.is_none(),
                );
                let insets_changed = self.renderer.as_mut().is_some_and(|r| r.set_insets(insets));
                if ((insets_changed && !self.sidebar_resize_pending && self.gutter_drag.is_none())
                    || self.first_frame.is_none())
                    && let Some(size) = self.window.as_ref().map(|w| w.inner_size())
                {
                    self.resize_session(size);
                }
                let sidebar_sections = self.sidebar_sections();
                let update_label = self.update_label();
                let (left_panels, right_panels) = {
                    use crate::ui::dock::DockSide;
                    let window_w = surface_w as f32 / ui_scale.max(0.1);
                    match self.solo {
                        // The tools panel's own window: the panel fills it.
                        Some(detach_ui::DetachKind::Tools) => {
                            (Vec::new(), vec![(SidebarSection::Files, window_w)])
                        }
                        Some(detach_ui::DetachKind::Tab(_)) => (Vec::new(), Vec::new()),
                        None => (
                            self.dock
                                .visible(DockSide::Left, window_w, |s| self.dock_shown(s)),
                            self.dock
                                .visible(DockSide::Right, window_w, |s| self.dock_shown(s)),
                        ),
                    }
                };
                let right_panels_px = sb_w_px.1;
                let tabs_visible = self.show_tabs();
                // The file viewer (SPEC 13), gathered before the renderer is
                // borrowed.
                let viewer_on = self.viewer_active();
                if viewer_on {
                    self.request_highlights(now);
                }
                let viewer_top = self.viewer_top(now);
                let viewer_badge = self.viewer_badge();
                let viewer_editor = if viewer_on {
                    self.editor_name()
                } else {
                    String::new()
                };
                let viewer_diff_layout = self.diff_layout_preference();
                let viewer_hunk = self.diff_hunk_label();
                let content_zoom = self.settings.config.layout.content_zoom;
                let viewer_font_px =
                    ((self.settings.config.font.size + self.font_zoom) * content_zoom * win_scale)
                        .round()
                        .max(8.0);
                let code_editor = &self.settings.config.code_editor;
                let editor_font_px = (code_editor.font_px(self.settings.config.font.size)
                    * self.zoom_factor()
                    * content_zoom
                    * win_scale)
                    .round()
                    .max(8.0);
                let editor_line_h = (editor_font_px * code_editor.line_height).round();
                // The browser panel and the floating explorer (SPEC 14).
                // The browser stays in the main window (v0.19.0).
                let browser_shown =
                    self.solo.is_none() && self.browser.open && self.browser_embedded();
                let browser_servers = if browser_shown {
                    self.browser_servers()
                } else {
                    Vec::new()
                };
                let browser_float_px = if browser_shown
                    && self.browser.mode == crate::ui::float::PanelMode::Floating
                {
                    self.float_rect_px(crate::ui::float::PanelKind::Browser)
                } else {
                    None
                };
                let explorer_float_px = if self.explorer_floating() {
                    self.float_rect_px(crate::ui::float::PanelKind::Explorer)
                } else {
                    None
                };
                // The mosaic's windows (v0.17.0), gathered before the
                // renderer is borrowed.
                let pane_ids = self.visible_panes();
                let pane_group = self.visible_group();
                let pane_members = self.group_members(pane_group);
                let pane_active = self.tabs.active_id();
                let pane_headers = self.pane_headers(&pane_ids, self.effective_ui_scale());
                // The detach button of each window (v0.19.0); the title bar
                // has the one of a window of its own.
                let detach_of = |id: TabId| self.solo.is_none() && self.can_detach(id);
                let pane_detach: Vec<(TabId, bool)> =
                    pane_ids.iter().map(|&id| (id, detach_of(id))).collect();
                let viewer_window = |tab: &Tab| {
                    tab.is_viewer().then(|| crate::ui::viewer::ViewerWindow {
                        id: tab.id,
                        maximized: self.is_maximized(tab.id),
                        can_maximize: pane_ids.len() > 1,
                        detach: detach_of(tab.id),
                        alone: self.solo.is_some(),
                    })
                };
                let focused_window = self.tabs.active().and_then(viewer_window);
                let pane_windows: Vec<(TabId, crate::ui::viewer::ViewerWindow)> = self
                    .tabs
                    .tabs()
                    .iter()
                    .filter_map(|t| viewer_window(t).map(|w| (t.id, w)))
                    .collect();
                let active_group = self.tabs.active().map(|t| t.group);
                // The files, diffs and endpoints, under their terminals.
                let session_windows = self.session_windows();
                let alerts_count = self.alerts_count();
                // The Sessions panel: each group's header over its sessions.
                let group_heads: Vec<(TabId, u64, String, usize)> = {
                    let mut out = Vec::new();
                    let mut last = None;
                    for t in self.tabs.tabs().iter().filter(|t| !t.is_viewer()) {
                        if last != Some(t.group) {
                            let count = self
                                .tabs
                                .tabs()
                                .iter()
                                .filter(|x| x.group == t.group && !x.is_viewer())
                                .count();
                            let name = self.group_name(t.group).unwrap_or("Group").to_owned();
                            out.push((t.id, t.group, name, count));
                            last = Some(t.group);
                        }
                    }
                    out
                };
                let pane_drag = self.pane_drag.filter(|d| d.active);
                let drag_active = pane_drag.is_some();
                // The tools panel's own window draws no terminal.
                let tools_solo = self.solo_tools();
                let tools_away = self.solo.is_none() && self.tools_detached();
                // A detached window moving: where dropping it docks it.
                let drop_zone = if self.solo.is_none() {
                    self.drop_zone()
                } else {
                    None
                };
                let pane_titles: Vec<(TabId, String)> = pane_ids
                    .iter()
                    .filter_map(|&id| {
                        let tab = self.tabs.get(id)?;
                        let title = if tab.is_viewer() {
                            tab.view
                                .path()
                                .map(|p| self.viewer_relative(p))
                                .unwrap_or_else(|| tab.display_title(self.home_dir.as_deref()))
                        } else {
                            tab.display_title(self.home_dir.as_deref())
                        };
                        Some((id, title))
                    })
                    .collect();
                let Some(renderer) = &mut self.renderer else {
                    return;
                };
                renderer.set_suppress_native_grid(
                    blocks_active || viewer_on || drag_active || tools_solo || phone_active,
                );
                let bell_visible = self.tabs.active().is_some_and(|tab| tab.bell.visible(now));
                renderer.set_bell(bell_visible);
                self.ui_draw.clear();
                let [w, h] = renderer.surface_size();
                let viewport = Rect::new(0.0, 0.0, w as f32, h as f32);
                let ui_scale = self.settings.config.ui_scale
                    * zoom_factor(self.settings.config.font.size, self.font_zoom)
                    * renderer.scale();
                let insets = renderer.insets();
                self.text_cache.set_scale(ui_scale);
                let mut hits = self.ui_state.take_hits_scratch();
                let mut overlay_drawn = None;
                self.scrollbars.begin_frame();
                let hovered_widget = self.ui_state.hovered;
                let copied_widget = self.copied_feedback.map(|(id, _)| id);

                if drag_active || tools_solo {
                    // While a window is dragged every window is drawn by
                    // the mosaic, so the dragged one can follow the pointer.
                } else if viewer_on {
                    let area = Rect::new(
                        insets.left,
                        insets.top,
                        (viewport.w - insets.left - insets.right).max(0.0),
                        (viewport.h - insets.top - insets.bottom + editor_h_px).max(0.0),
                    );
                    if let Some(tab) = self.tabs.active_mut() {
                        let key = AnimKey::ViewerScroll(tab.id.0);
                        if self.ui_state.anims.has(key)
                            && !self.ui_state.anims.is_key_active(key, now)
                        {
                            self.ui_state.anims.remove(key);
                        }
                        {
                            let view = &mut tab.view;
                            let indent = view.text().map_or(
                                crate::files::indent::FileIndent {
                                    tab_size: self.settings.config.code_editor.tab_size,
                                    insert_spaces: self.settings.config.code_editor.insert_spaces,
                                },
                                |fv| {
                                    fv.effective_indent(
                                        self.settings.config.code_editor.tab_size,
                                        self.settings.config.code_editor.insert_spaces,
                                    )
                                },
                            );
                            let params = crate::ui::viewer::ViewerParams {
                                details_open: self.media_details,
                                area,
                                font_px: viewer_font_px,
                                line_h: cell_metrics.height,
                                top: viewer_top,
                                badge: viewer_badge,
                                editor_name: &viewer_editor,
                                diff_layout: viewer_diff_layout,
                                hunk_label: viewer_hunk.clone(),
                                window: focused_window,
                                focused: self.window_focused && matches!(self.prompt, Prompt::None),
                                tab_size: indent.tab_size,
                                insert_spaces: indent.insert_spaces,
                                editor_font_px,
                                editor_line_h,
                                indent_guides: self.settings.config.code_editor.indent_guides,
                                color_swatches: self.settings.config.code_editor.color_swatches,
                                inline_diagnostics: self
                                    .settings
                                    .config
                                    .code_editor
                                    .inline_diagnostics,
                                word_wrap: self.settings.config.code_editor.word_wrap,
                                bracket_matching: self.settings.config.code_editor.bracket_matching,
                                code: self.code_colors,
                                markdown: self.settings.config.markdown,
                            };
                            crate::ui::viewer::render_viewer(
                                view,
                                &params,
                                &self.ui_state,
                                &self.settings.theme,
                                ui_scale,
                                renderer,
                                &mut self.text_cache,
                                &mut self.ui_draw,
                                &mut hits,
                            );
                            {
                                let showing_image = view.showing_image();
                                let md_scroll = view.markdown().map(|md| {
                                    (
                                        view.layout().body,
                                        ScrollMetrics {
                                            content: md.total_height.max(md.body.h),
                                            view: md.body.h,
                                            offset: md.scroll_y,
                                        },
                                    )
                                });
                                let layout = view.layout();
                                let mut p = Painter::new(
                                    renderer,
                                    &mut self.text_cache,
                                    &mut self.ui_draw,
                                    &self.settings.theme,
                                    ui_scale,
                                );
                                let drawn = showing_image || md_scroll.is_some();
                                if let Some(diff) = view.diff().filter(|_| !drawn) {
                                    crate::ui::viewer::diff::render_hunk_marks(
                                        &mut p,
                                        diff,
                                        layout.body,
                                    );
                                }
                                if !showing_image {
                                    let (track_rect, metrics) = md_scroll.unwrap_or_else(|| {
                                        (
                                            layout.body,
                                            ScrollMetrics {
                                                content: view.max_scroll() * layout.line_h
                                                    + layout.body.h,
                                                view: layout.body.h,
                                                offset: viewer_top * layout.line_h,
                                            },
                                        )
                                    });
                                    self.scrollbars.draw(
                                        &mut p,
                                        ScrollTarget::Viewer,
                                        track_rect,
                                        metrics,
                                        now,
                                    );
                                }
                            }
                        }
                    }
                    self.ui_draw.finish_layer();
                } else if phone_active {
                    // Sized by the phone: its rows, clipped to the window.
                    let layout = renderer.layout();
                    let cell = layout.cell;
                    let padding = layout.origin[0] - insets.left;
                    let content = Rect::new(
                        insets.left,
                        insets.top,
                        (viewport.w - insets.left - insets.right).max(0.0),
                        (viewport.h - insets.top - insets.bottom + editor_h_px).max(0.0),
                    );
                    if let Some(tab) = self.tabs.active_mut() {
                        let lth = tab
                            .session
                            .command_log()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .lines_to_history();
                        let mut term = tab.session.term().lock();
                        term.reset_damage();
                        let area =
                            remote_ui::phone_area(&term, content, padding, cell.width, cell.height);
                        let rows = remote_ui::phone_rows(&term, lth, content, area, cell.height);
                        let cursor =
                            remote_ui::phone_cursor(&term, content, area, cell.width, cell.height);
                        let snap = crate::renderer::snapshot_projected_rows(&term, &rows, lth);
                        drop(term);
                        let mut p = Painter::new(
                            renderer,
                            &mut self.text_cache,
                            &mut self.ui_draw,
                            &self.settings.theme,
                            ui_scale,
                        );
                        remote_ui::draw_phone_frame(&mut p, content, area, padding);
                        self.ui_draw.finish_layer();
                        renderer.emit_projected_snapshot(
                            &snap,
                            &Highlights::default(),
                            &mut self.ui_draw,
                        );
                        if let Some(cursor) = cursor {
                            let color = crate::ui::layout::rgba(self.settings.theme.cursor, 0.6);
                            let mut p = Painter::new(
                                renderer,
                                &mut self.text_cache,
                                &mut self.ui_draw,
                                &self.settings.theme,
                                ui_scale,
                            );
                            p.rect(cursor, color, None, 0.0, content);
                        }
                    }
                    self.ui_draw.finish_layer();
                } else if blocks_active {
                    let block_area = Rect::new(
                        insets.left,
                        insets.top,
                        (viewport.w - insets.left - insets.right).max(0.0),
                        (viewport.h - insets.top - insets.bottom).max(0.0),
                    );
                    let metrics = BlockMetrics::scaled(cell_metrics.height, ui_scale);
                    if let Some(tab) = self.tabs.active_mut() {
                        let git_branch = tab.git_status.as_ref().map(|g| g.branch.clone());
                        let log = tab
                            .session
                            .command_log()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        let lines_to_history = log.lines_to_history();
                        let oldest_available = log.oldest_available_line();
                        let running_elapsed = log.running_elapsed();
                        let (cur_abs, banner) = {
                            let term = tab.session.term().lock();
                            let cur_abs = AbsLine(
                                lines_to_history + term.grid().cursor.point.line.0.max(0) as u64,
                            );
                            let banner = detect_banner_lines(
                                &term,
                                log.first_prompt_line(),
                                lines_to_history,
                            );
                            (cur_abs, banner)
                        };
                        let restored = log.restored().cloned();
                        tab.blocks.restored_separator = restored.as_ref().map(|r| r.separator);
                        let restored_label = restored.as_ref().map(|r| {
                            crate::restore::prelude::separator_label(
                                r,
                                crate::localtime::cached_offset_secs(),
                            )
                        });
                        let moved = tab.blocks.rebuild(
                            log.records(),
                            cur_abs,
                            oldest_available,
                            banner,
                            git_branch.as_deref(),
                            metrics,
                            block_area.h,
                        );
                        crate::smooth::apply_blocks(
                            &mut tab.blocks,
                            &mut self.ui_state.anims,
                            AnimKey::SmoothScroll(tab.id.0),
                            moved,
                            block_area.h,
                            now,
                        );
                        renderer.set_grid_scroll(0.0);
                        let blocks_ctx = BlocksRenderContext {
                            restored_label: restored_label.as_deref(),
                            area: block_area,
                            records: log.records(),
                            running_elapsed,
                            home: self.home_dir.as_deref(),
                            metrics,
                            scale: ui_scale,
                            theme: &self.settings.theme,
                            hovered: hovered_widget,
                            copied_widget,
                            hovered_block: self.hovered_block,
                            utc_offset_secs: crate::localtime::cached_offset_secs(),
                        };
                        // Pass 1 (lock-free): block surfaces, headers & banners.
                        let projected_rows = render_blocks_surfaces(
                            &tab.blocks,
                            &blocks_ctx,
                            renderer,
                            &mut self.text_cache,
                            &mut self.ui_draw,
                            &mut hits,
                        );
                        // Brief `term.lock()` ONLY for search range, selection &
                        // copying the visible projected cells (no shaping or GPU upload).
                        let (highlights, snapshot) = {
                            let mut term = tab.session.term().lock();
                            let (matches, current_match) = match self.prompt {
                                Prompt::Search => {
                                    let vis_range = tab.blocks.visible_range(block_area.h);
                                    let history_size = term.grid().history_size();
                                    let screen_lines = term.screen_lines();
                                    let mut min_g: Option<alacritty_terminal::index::Line> = None;
                                    let mut max_g: Option<alacritty_terminal::index::Line> = None;
                                    for idx in vis_range {
                                        let entry = &tab.blocks.entries[idx];
                                        if let Some(first) = entry.first_visible_line
                                            && entry.visible_line_count > 0
                                        {
                                            let last = AbsLine(
                                                first
                                                    .0
                                                    .saturating_add(entry.visible_line_count - 1),
                                            );
                                            if let Some(g0) = abs_line_to_grid_line(
                                                first,
                                                lines_to_history,
                                                history_size,
                                                screen_lines,
                                            ) {
                                                min_g = Some(min_g.map_or(g0, |m| m.min(g0)));
                                            }
                                            if let Some(g1) = abs_line_to_grid_line(
                                                last,
                                                lines_to_history,
                                                history_size,
                                                screen_lines,
                                            ) {
                                                max_g = Some(max_g.map_or(g1, |m| m.max(g1)));
                                            }
                                        }
                                    }
                                    if let (Some(t), Some(b)) = (min_g, max_g) {
                                        tab.search.update_visible_range(&term, t, b);
                                    } else {
                                        tab.search.visible.clear();
                                    }
                                    (tab.search.visible.clone(), tab.search.current.clone())
                                }
                                _ => (Vec::new(), None),
                            };
                            let highlights = Highlights {
                                selection: term.selection.as_ref().and_then(|s| s.to_range(&term)),
                                matches,
                                current_match,
                                hover_link: self
                                    .hover_link
                                    .as_ref()
                                    .map(|link| (link.start, link.end)),
                                restored_before: restored
                                    .as_ref()
                                    .map(|r| session_ui::grid_line(r.separator, lines_to_history)),
                            };
                            let snapshot = (!projected_rows.is_empty()).then(|| {
                                crate::renderer::snapshot_projected_rows(
                                    &term,
                                    &projected_rows,
                                    lines_to_history,
                                )
                            });
                            if matches!(self.prompt, Prompt::Search | Prompt::PasteConfirm(_)) {
                                renderer.update_grid(&mut term, &highlights);
                            } else {
                                term.reset_damage();
                            }
                            (highlights, snapshot)
                        };
                        // Pass 2 (lock-free): shape, rasterize & upload projected rows.
                        if let Some(snap) = snapshot.as_ref().filter(|s| !s.is_empty()) {
                            self.ui_draw.finish_layer();
                            renderer.emit_projected_snapshot(snap, &highlights, &mut self.ui_draw);
                        }
                        // Pass 3 (lock-free): sticky header.
                        render_blocks_sticky(
                            &tab.blocks,
                            &blocks_ctx,
                            renderer,
                            &mut self.text_cache,
                            &mut self.ui_draw,
                            &mut hits,
                        );
                        let elapsed_str = running_elapsed.map(format_duration);
                        let last_status = log
                            .records()
                            .iter()
                            .rev()
                            .find(|r| r.state != CommandState::Running)
                            .map(|r| (r.state, r.exit_code, r.duration));
                        drop(log);
                        {
                            let mut p = Painter::new(
                                renderer,
                                &mut self.text_cache,
                                &mut self.ui_draw,
                                &self.settings.theme,
                                ui_scale,
                            );
                            let metrics = ScrollMetrics {
                                content: tab.blocks.total_height,
                                view: block_area.h,
                                offset: tab.blocks.scroll_y,
                            };
                            self.scrollbars.draw(
                                &mut p,
                                ScrollTarget::Blocks,
                                block_area,
                                metrics,
                                now,
                            );
                            if tab.blocks.is_scrolled_up(block_area.h) {
                                crate::ui::widgets::scroll_to_bottom_button(
                                    &mut p,
                                    &self.ui_state,
                                    &mut hits,
                                    block_area,
                                    &self.nav_tooltips.scroll_bottom,
                                );
                            }
                        }

                        self.ui_draw.finish_layer();
                        let editor_rect = Rect::new(
                            insets.left,
                            (viewport.h - insets.bottom).max(insets.top),
                            (viewport.w - insets.left - insets.right).max(0.0),
                            editor_h_px,
                        );
                        let ed_font_px = ((self.settings.config.font.size + self.font_zoom)
                            * win_scale)
                            .round()
                            .max(10.0);
                        self.editor_area = editor_rect;
                        let ed_ctx = EditorRenderContext {
                            area: editor_rect,
                            profile: Some(&tab.profile),
                            cwd: tab.cwd.as_deref(),
                            home: self.home_dir.as_deref(),
                            git_branch: git_branch.as_deref(),
                            shell: tab.profile.kind(),
                            max_height_lines: self.settings.config.editor.max_height_lines,
                            font_size_px: ed_font_px,
                            line_height_px: cell_metrics.height,
                            cell_width_px: cell_metrics.width,
                            scale: ui_scale,
                            theme: &self.settings.theme,
                            command_index: &self.command_index,
                            finished_command: tab.last_finished_cmd_id,
                            completion_provider: &self.suggest,
                            project: tab.project_root.as_deref(),
                            ghost_enabled: mode == InputMode::Editor && self.completion.is_none(),
                            dimmed_direct: mode == InputMode::DirectCommand,
                            running_elapsed: elapsed_str.as_deref(),
                            hovered: hovered_widget,
                            cursor_visible: true,
                            focused: self.window_focused
                                && mode == InputMode::Editor
                                && matches!(self.prompt, Prompt::None)
                                && self.settings_ui.is_none(),
                            last_status,
                        };
                        let caret_motion = self.settings.config.ui.smooth_cursor.then_some((
                            &mut self.ui_state.anims,
                            tab.id.0,
                            now,
                        ));
                        tab.editor_layout = render_editor(
                            &mut tab.editor,
                            &ed_ctx,
                            caret_motion,
                            renderer,
                            &mut self.text_cache,
                            &mut self.ui_draw,
                            &mut hits,
                        );
                        self.ui_draw.finish_layer();
                        // The popup lives only with the editor of its tab.
                        if mode != InputMode::Editor
                            || self.completion.as_ref().is_some_and(|p| p.tab != tab.id)
                        {
                            self.completion = None;
                        }
                        if let Some(popup) = &mut self.completion {
                            let bounds = Rect::new(
                                insets.left,
                                insets.top,
                                (viewport.w - insets.left - insets.right).max(0.0),
                                (viewport.h - insets.top - insets.bottom + editor_h_px).max(0.0),
                            );
                            let from = self.ui_draw.mark();
                            render_completion_popup(
                                popup,
                                tab.editor.cursor_pixel_rect(),
                                bounds,
                                &self.ui_state,
                                &self.settings.theme,
                                ui_scale,
                                renderer,
                                &mut self.text_cache,
                                &mut self.ui_draw,
                                &mut hits,
                            );
                            {
                                let mut p = Painter::new(
                                    renderer,
                                    &mut self.text_cache,
                                    &mut self.ui_draw,
                                    &self.settings.theme,
                                    ui_scale,
                                );
                                let row_h = p.s(design::metric_row_compact_h());
                                let metrics = row_metrics(
                                    popup.items.len(),
                                    crate::ui::completion_popup::MAX_VISIBLE_ROWS,
                                    popup.scroll,
                                    row_h,
                                );
                                self.scrollbars.draw(
                                    &mut p,
                                    ScrollTarget::Completion,
                                    popup.rect,
                                    metrics,
                                    now,
                                );
                            }
                            overlay_drawn =
                                Some((OverlayKind::Completion, from, self.ui_draw.mark()));
                        }
                    }
                } else if let Some(tab) = self.tabs.active_mut() {
                    let mut term = tab.session.term().lock();
                    // Smooth scroll (SPEC 12): the whole lines go to the
                    // display offset, the fraction moves the grid in pixels.
                    let cell_h = renderer.cell().height;
                    let lth = tab.session.lines_to_history();
                    let frac = crate::smooth::apply_grid(
                        &mut term,
                        &mut self.ui_state.anims,
                        AnimKey::SmoothScroll(tab.id.0),
                        lth,
                        &mut tab.scroll_seen,
                        now,
                    );
                    renderer.set_grid_scroll((frac * cell_h).round());
                    let (matches, current_match) = match self.prompt {
                        Prompt::Search => {
                            tab.search.update_visible(&term);
                            (tab.search.visible.clone(), tab.search.current.clone())
                        }
                        _ => (Vec::new(), None),
                    };
                    let (classic_lth, restored) = {
                        let log = tab
                            .session
                            .command_log()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        (log.lines_to_history(), log.restored().cloned())
                    };
                    let restored_line = restored
                        .as_ref()
                        .map(|r| session_ui::grid_line(r.separator, classic_lth));
                    let highlights = Highlights {
                        selection: term.selection.as_ref().and_then(|s| s.to_range(&term)),
                        matches,
                        current_match,
                        hover_link: self.hover_link.as_ref().map(|link| (link.start, link.end)),
                        // On the alternate screen nothing is restored.
                        restored_before: restored_line
                            .filter(|_| !term.mode().contains(TermMode::ALT_SCREEN)),
                    };
                    renderer.update_grid(&mut term, &highlights);
                    let layout = renderer.layout();
                    if frac > 0.0 {
                        // The line coming in at the top, above the screen.
                        let display = term.grid().display_offset() as u64;
                        let lth = tab
                            .session
                            .command_log()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .lines_to_history();
                        if lth > display {
                            let clip = Rect::new(
                                insets.left,
                                insets.top,
                                (viewport.w - insets.left - insets.right).max(0.0),
                                (viewport.h - insets.top - insets.bottom).max(0.0),
                            );
                            let row = ProjectedRow {
                                abs_line: AbsLine(lth - display - 1),
                                x_px: layout.origin[0],
                                y_px: layout.origin[1] - cell_h + (frac * cell_h).round(),
                                clip: clip.clip_array(),
                            };
                            let snap = crate::renderer::snapshot_projected_rows(&term, &[row], lth);
                            renderer.emit_projected_snapshot(&snap, &highlights, &mut self.ui_draw);
                        }
                    }
                    // Smooth cursor (SPEC 12, `ui.smooth_cursor`): it slides
                    // to its new cell; never on the alternate screen, and it
                    // jumps while the view scrolls.
                    let display_now = term.grid().display_offset();
                    let cursor_keys = (
                        AnimKey::SmoothCursor(tab.id.0 << 2),
                        AnimKey::SmoothCursor((tab.id.0 << 2) | 1),
                    );
                    let slide = self.settings.config.ui.smooth_cursor
                        && !term.mode().contains(TermMode::ALT_SCREEN);
                    let mut offset = [0.0; 2];
                    if slide && let Some((col, row)) = renderer.cursor_cell() {
                        let cell = renderer.cell();
                        let tx = col as f32 * cell.width;
                        let ty = row as f32 * cell.height;
                        let anims = &mut self.ui_state.anims;
                        let snap = !anims.has(cursor_keys.0)
                            || !anims.has(cursor_keys.1)
                            || frac > 0.0
                            || self.cursor_display != Some((tab.id, display_now));
                        let x = anims.slide(cursor_keys.0, tx, anim::CURSOR, snap, now);
                        let y = anims.slide(cursor_keys.1, ty, anim::CURSOR, snap, now);
                        offset = [(x - tx).round(), (y - ty).round()];
                    } else {
                        self.ui_state.anims.remove(cursor_keys.0);
                        self.ui_state.anims.remove(cursor_keys.1);
                    }
                    self.cursor_display = Some((tab.id, display_now));
                    renderer.set_cursor_offset(offset);
                    let grid = term.grid();
                    let (history, rows, display) = (
                        grid.history_size(),
                        grid.screen_lines(),
                        grid.display_offset(),
                    );
                    let alt_screen = term.mode().contains(TermMode::ALT_SCREEN);
                    drop(term);
                    let area = Rect::new(
                        insets.left,
                        insets.top,
                        (viewport.w - insets.left - insets.right).max(0.0),
                        (viewport.h - insets.top - insets.bottom).max(0.0),
                    );
                    // The restored session's band over its blank line (SPEC 14).
                    if let (Some(r), Some(line), false) = (&restored, restored_line, alt_screen) {
                        let row = line.0 + display as i32;
                        if (0..rows as i32).contains(&row) {
                            let y =
                                layout.origin[1] + row as f32 * cell_h + (frac * cell_h).round();
                            let band = Rect::new(
                                area.x + (crate::ui::design::SPACE[2] * ui_scale).round(),
                                y,
                                (area.w - 2.0 * (crate::ui::design::SPACE[2] * ui_scale).round())
                                    .max(0.0),
                                cell_h,
                            );
                            let label = crate::restore::prelude::separator_label(
                                r,
                                crate::localtime::cached_offset_secs(),
                            );
                            let mut p = Painter::new(
                                renderer,
                                &mut self.text_cache,
                                &mut self.ui_draw,
                                &self.settings.theme,
                                ui_scale,
                            );
                            crate::blocks::render::render_restored_separator(
                                &mut p, band, area, &label,
                            );
                        }
                    }
                    let metrics = ScrollMetrics {
                        content: (history + rows) as f32 * cell_h,
                        view: rows as f32 * cell_h,
                        offset: history.saturating_sub(display) as f32 * cell_h,
                    };
                    let mut p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    self.scrollbars
                        .draw(&mut p, ScrollTarget::Grid, area, metrics, now);
                    if display > 0 && !alt_screen {
                        crate::ui::widgets::scroll_to_bottom_button(
                            &mut p,
                            &self.ui_state,
                            &mut hits,
                            area,
                            &self.nav_tooltips.scroll_bottom,
                        );
                    }
                }
                // The mosaic (v0.17.0): each window's card, the content of
                // the windows the native pipeline does not draw (all of them
                // while one is dragged), the gutters, and the dragged window
                // over the rest, faded under the pointer.
                // Under the settings or the Stats view nothing of the mosaic
                // takes the pointer: no gutter hover, no window headers.
                let overlay_over_mosaic =
                    self.settings_ui.is_some() || matches!(self.prompt, Prompt::Stats(_));
                let hits_before_mosaic = hits.len();
                {
                    use crate::ui::mosaic::{self, PaneItem};
                    let eff = ui_scale;
                    let area = Self::mosaic_area(work_insets, w, h, eff, self.solo.is_some());
                    let gap = Self::pane_gap(eff, self.solo.is_some());
                    let border = Self::pane_border(eff, self.solo.is_some());
                    let windows = mosaic::GroupWindows {
                        id: pane_group,
                        members: &pane_members,
                        active: pane_active,
                        min: Self::split_min(eff),
                    };
                    let targets = mosaic::layout(
                        &mut self.mosaic,
                        &windows,
                        area,
                        &pane_ids,
                        gap,
                        &pane_headers,
                        border,
                    );
                    self.mosaic.panes = targets.clone();
                    if self.solo.is_none() {
                        let frames: Vec<_> = targets.iter().map(|p| p.frame).collect();
                        let around = crate::ui::layout::Rect::new(
                            area.x - gap,
                            area.y - gap,
                            area.w + gap * 2.0,
                            area.h + gap * 2.0,
                        );
                        let mut p = Painter::new(
                            renderer,
                            &mut self.text_cache,
                            &mut self.ui_draw,
                            &self.settings.theme,
                            ui_scale,
                        );
                        mosaic::render_backdrop(&mut p, around, &frames);
                    }
                    let active_id = self.tabs.active_id();
                    let dragged = pane_drag.map(|d| d.id);
                    // The terminal a file of the tree is dragged over.
                    let drop_target = self
                        .sidebar
                        .files
                        .drag
                        .as_ref()
                        .filter(|d| d.active)
                        .and_then(|d| d.terminal);
                    let mut order: Vec<&mosaic::PaneRect> =
                        targets.iter().filter(|p| Some(p.id) != dragged).collect();
                    order.extend(targets.iter().filter(|p| Some(p.id) == dragged));
                    let line_h = cell_metrics.height;
                    let padding = renderer.padding();
                    for pane in order {
                        let id = pane.id;
                        // Windows slide to their new place (a new one appears
                        // there at once).
                        // Only a drag slides the windows: opening, closing and
                        // resizing place them at once, with their content.
                        let snap = !drag_active || !self.ui_state.anims.has(AnimKey::Pane(id.0, 0));
                        let mut v = [0.0f32; 4];
                        for (i, target) in [pane.frame.x, pane.frame.y, pane.frame.w, pane.frame.h]
                            .into_iter()
                            .enumerate()
                        {
                            v[i] = self.ui_state.anims.slide(
                                AnimKey::Pane(id.0, i as u8),
                                target,
                                crate::ui::anim::BASE,
                                snap,
                                now,
                            );
                        }
                        let frame = Rect::new(v[0], v[1], v[2], v[3]);
                        let header = pane.content.y - pane.frame.y;
                        let content = Rect::new(
                            frame.x + border,
                            frame.y + header,
                            (frame.w - border * 2.0).max(0.0),
                            (frame.h - header - border).max(0.0),
                        );
                        if Some(id) == dragged || Some(id) == drop_target {
                            let mut p = Painter::new(
                                renderer,
                                &mut self.text_cache,
                                &mut self.ui_draw,
                                &self.settings.theme,
                                ui_scale,
                            );
                            mosaic::render_drop_slot(&mut p, pane.frame, viewport);
                        }
                        let from = self.ui_draw.mark();
                        let native = Some(id) == active_id && !drag_active;
                        let blocks_mode = self.tabs.get(id).is_some_and(|t| {
                            t.view.is_terminal()
                                && matches!(
                                    t.input_mode,
                                    InputMode::Editor | InputMode::DirectCommand
                                )
                        });
                        if !native
                            && phone_sized == Some(id)
                            && let Some(tab) = self.tabs.get_mut(id)
                        {
                            let lth = tab
                                .session
                                .command_log()
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .lines_to_history();
                            let term = tab.session.term().lock();
                            let cell_w = cell_metrics.width;
                            let area =
                                remote_ui::phone_area(&term, content, padding, cell_w, line_h);
                            let rows = remote_ui::phone_rows(&term, lth, content, area, line_h);
                            let snap = crate::renderer::snapshot_projected_rows(&term, &rows, lth);
                            drop(term);
                            renderer.emit_projected_snapshot(
                                &snap,
                                &Highlights::default(),
                                &mut self.ui_draw,
                            );
                        } else if !native
                            && blocks_mode
                            && let Some(tab) = self.tabs.get_mut(id)
                        {
                            // Its blocks and its input editor, as when it is
                            // focused (no caret, no hover).
                            let max_lines = self.settings.config.editor.max_height_lines;
                            let ed_h = mosaic_ui::editor_px(tab, max_lines, line_h, ui_scale);
                            let block_area = Rect::new(
                                content.x,
                                content.y,
                                content.w,
                                (content.h - ed_h).max(0.0),
                            );
                            let metrics = BlockMetrics::scaled(line_h, ui_scale);
                            let git_branch = tab.git_status.as_ref().map(|g| g.branch.clone());
                            let log = tab
                                .session
                                .command_log()
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            let lines_to_history = log.lines_to_history();
                            let running_elapsed = log.running_elapsed();
                            let (cur_abs, banner) = {
                                let term = tab.session.term().lock();
                                let cur_abs = AbsLine(
                                    lines_to_history
                                        + term.grid().cursor.point.line.0.max(0) as u64,
                                );
                                let banner = detect_banner_lines(
                                    &term,
                                    log.first_prompt_line(),
                                    lines_to_history,
                                );
                                (cur_abs, banner)
                            };
                            let restored = log.restored().cloned();
                            tab.blocks.restored_separator = restored.as_ref().map(|r| r.separator);
                            let restored_label = restored.as_ref().map(|r| {
                                crate::restore::prelude::separator_label(
                                    r,
                                    crate::localtime::cached_offset_secs(),
                                )
                            });
                            tab.blocks.rebuild(
                                log.records(),
                                cur_abs,
                                log.oldest_available_line(),
                                banner,
                                git_branch.as_deref(),
                                metrics,
                                block_area.h,
                            );
                            let highlights = Highlights {
                                restored_before: restored
                                    .as_ref()
                                    .map(|r| session_ui::grid_line(r.separator, lines_to_history)),
                                ..Highlights::default()
                            };
                            let blocks_ctx = BlocksRenderContext {
                                restored_label: restored_label.as_deref(),
                                area: block_area,
                                records: log.records(),
                                running_elapsed,
                                home: self.home_dir.as_deref(),
                                metrics,
                                scale: ui_scale,
                                theme: &self.settings.theme,
                                hovered: None,
                                copied_widget: None,
                                hovered_block: None,
                                utc_offset_secs: crate::localtime::cached_offset_secs(),
                            };
                            let projected_rows = render_blocks_surfaces(
                                &tab.blocks,
                                &blocks_ctx,
                                renderer,
                                &mut self.text_cache,
                                &mut self.ui_draw,
                                &mut hits,
                            );
                            let snapshot = (!projected_rows.is_empty()).then(|| {
                                let term = tab.session.term().lock();
                                crate::renderer::snapshot_projected_rows(
                                    &term,
                                    &projected_rows,
                                    lines_to_history,
                                )
                            });
                            if let Some(snap) = snapshot.as_ref().filter(|s| !s.is_empty()) {
                                self.ui_draw.finish_layer();
                                renderer.emit_projected_snapshot(
                                    snap,
                                    &highlights,
                                    &mut self.ui_draw,
                                );
                            }
                            render_blocks_sticky(
                                &tab.blocks,
                                &blocks_ctx,
                                renderer,
                                &mut self.text_cache,
                                &mut self.ui_draw,
                                &mut hits,
                            );
                            let elapsed_str = running_elapsed.map(format_duration);
                            let last_status = log
                                .records()
                                .iter()
                                .rev()
                                .find(|r| r.state != CommandState::Running)
                                .map(|r| (r.state, r.exit_code, r.duration));
                            drop(log);
                            self.ui_draw.finish_layer();
                            if ed_h > 0.0 {
                                let ed_ctx = EditorRenderContext {
                                    area: Rect::new(
                                        content.x,
                                        content.bottom() - ed_h,
                                        content.w,
                                        ed_h,
                                    ),
                                    profile: Some(&tab.profile),
                                    cwd: tab.cwd.as_deref(),
                                    home: self.home_dir.as_deref(),
                                    git_branch: git_branch.as_deref(),
                                    shell: tab.profile.kind(),
                                    max_height_lines: max_lines,
                                    font_size_px: viewer_font_px.max(10.0),
                                    line_height_px: line_h,
                                    cell_width_px: cell_metrics.width,
                                    scale: ui_scale,
                                    theme: &self.settings.theme,
                                    command_index: &self.command_index,
                                    finished_command: tab.last_finished_cmd_id,
                                    completion_provider: &self.suggest,
                                    project: tab.project_root.as_deref(),
                                    ghost_enabled: false,
                                    dimmed_direct: tab.input_mode == InputMode::DirectCommand,
                                    running_elapsed: elapsed_str.as_deref(),
                                    hovered: None,
                                    cursor_visible: false,
                                    focused: false,
                                    last_status,
                                };
                                render_editor(
                                    &mut tab.editor,
                                    &ed_ctx,
                                    None,
                                    renderer,
                                    &mut self.text_cache,
                                    &mut self.ui_draw,
                                    &mut hits,
                                );
                                self.ui_draw.finish_layer();
                            }
                        } else if !native && let Some(tab) = self.tabs.get_mut(id) {
                            if tab.view.is_terminal() {
                                let term = tab.session.term().lock();
                                let lth = tab
                                    .session
                                    .command_log()
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .lines_to_history();
                                let display =
                                    term.grid().display_offset().min(term.grid().history_size())
                                        as i64;
                                let rows: Vec<crate::renderer::ProjectedRow> = (0..term
                                    .screen_lines())
                                    .filter_map(|r| {
                                        let abs = i64::try_from(lth).ok()? + r as i64 - display;
                                        let abs = u64::try_from(abs).ok()?;
                                        let y_px = content.y + padding + r as f32 * line_h;
                                        (y_px < content.bottom()).then_some(
                                            crate::renderer::ProjectedRow {
                                                abs_line: AbsLine(abs),
                                                x_px: content.x + padding,
                                                y_px,
                                                clip: content.clip_array(),
                                            },
                                        )
                                    })
                                    .collect();
                                let snap =
                                    crate::renderer::snapshot_projected_rows(&term, &rows, lth);
                                drop(term);
                                renderer.emit_projected_snapshot(
                                    &snap,
                                    &Highlights::default(),
                                    &mut self.ui_draw,
                                );
                            } else {
                                let top = tab.view.scroll();
                                let indent = tab.view.text().map_or(
                                    crate::files::indent::FileIndent {
                                        tab_size: self.settings.config.code_editor.tab_size,
                                        insert_spaces: self
                                            .settings
                                            .config
                                            .code_editor
                                            .insert_spaces,
                                    },
                                    |fv| {
                                        fv.effective_indent(
                                            self.settings.config.code_editor.tab_size,
                                            self.settings.config.code_editor.insert_spaces,
                                        )
                                    },
                                );
                                let params = crate::ui::viewer::ViewerParams {
                                    details_open: self.media_details,
                                    area: content,
                                    font_px: viewer_font_px,
                                    line_h,
                                    top,
                                    badge: None,
                                    editor_name: &viewer_editor,
                                    diff_layout: viewer_diff_layout,
                                    hunk_label: None,
                                    window: pane_windows
                                        .iter()
                                        .find(|(t, _)| *t == id)
                                        .map(|(_, w)| *w),
                                    focused: false,
                                    tab_size: indent.tab_size,
                                    insert_spaces: indent.insert_spaces,
                                    editor_font_px,
                                    editor_line_h,
                                    indent_guides: self.settings.config.code_editor.indent_guides,
                                    color_swatches: self.settings.config.code_editor.color_swatches,
                                    inline_diagnostics: self
                                        .settings
                                        .config
                                        .code_editor
                                        .inline_diagnostics,
                                    word_wrap: self.settings.config.code_editor.word_wrap,
                                    bracket_matching: self
                                        .settings
                                        .config
                                        .code_editor
                                        .bracket_matching,
                                    code: self.code_colors,
                                    markdown: self.settings.config.markdown,
                                };
                                crate::ui::viewer::render_viewer(
                                    &mut tab.view,
                                    &params,
                                    &self.ui_state,
                                    &self.settings.theme,
                                    ui_scale,
                                    renderer,
                                    &mut self.text_cache,
                                    &mut self.ui_draw,
                                    &mut hits,
                                );
                            }
                        }
                        let Some(tab) = self.tabs.get(id) else {
                            continue;
                        };
                        if self.solo.is_some() {
                            // Its title bar names it and the window is its frame.
                            continue;
                        }
                        let title = pane_titles
                            .iter()
                            .find(|(t, _)| *t == id)
                            .map_or("", |(_, s)| s.as_str());
                        let item = PaneItem {
                            id,
                            title,
                            icon: if tab.is_viewer() {
                                if tab.view.diff().is_some() {
                                    Icon::GitCompare
                                } else {
                                    Icon::FileCode
                                }
                            } else {
                                statusbar::profile_icon(Some(&tab.profile))
                            },
                            brand: if tab.is_viewer() { None } else { tab.brand() },
                            focused: Some(id) == active_id && !self.mosaic.app_focus,
                            can_maximize: pane_ids.len() > 1,
                            maximized: self.mosaic.maximized_groups.contains(&tab.group),
                            bare: tab.is_viewer() || mosaic::header_h() == 0.0,
                            detach: pane_detach.iter().any(|&(d, can)| d == id && can),
                        };
                        let mut p = Painter::new(
                            renderer,
                            &mut self.text_cache,
                            &mut self.ui_draw,
                            &self.settings.theme,
                            ui_scale,
                        );
                        mosaic::render_frame(
                            &mut p,
                            &self.ui_state,
                            &mut hits,
                            &item,
                            frame,
                            viewport,
                        );
                        if let Some(drag) = pane_drag.filter(|d| d.id == id) {
                            let to = self.ui_draw.mark();
                            let dx = drag.pos[0] - drag.grab[0] - frame.x;
                            let dy = drag.pos[1] - drag.grab[1] - frame.y;
                            self.ui_draw
                                .lift(from, to, crate::ui::sidebar::DRAG_ALPHA, dx, dy);
                        }
                    }
                    let p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    mosaic::push_gutters(&p, &mut hits, &self.mosaic);
                    self.ui_draw.finish_layer();
                }
                if overlay_over_mosaic {
                    hits.truncate(hits_before_mosaic);
                }
                let active_tab = self.tabs.active();
                let cwd_path = active_tab.and_then(|t| t.cwd.as_deref());
                let active_profile = if self.bench.is_some() {
                    None
                } else {
                    active_tab.map(|t| &t.profile)
                };
                let profile_name = active_profile.map_or(APP_NAME, |p| p.name.as_str());
                let bar_title = active_tab.map_or_else(
                    || APP_NAME.to_owned(),
                    |t| t.display_title(self.home_dir.as_deref()),
                );
                let git_status = active_tab.and_then(|t| t.git_status.as_ref());
                let active_id = self.tabs.active_id();
                let tab_titles: Vec<String> = self
                    .tabs
                    .tabs()
                    .iter()
                    .map(|t| t.display_title(self.home_dir.as_deref()))
                    .collect();
                let renaming = match &self.prompt {
                    Prompt::RenameTab { id, text } => Some((*id, text.as_str())),
                    _ => None,
                };
                // The strip lists the sessions; with a file focused, the one it
                // goes under is the current one.
                let current_session = session_windows
                    .iter()
                    .find(|w| w.active)
                    .map_or(active_id, |w| w.owner);
                let tab_items: Vec<TabItem<'_>> = self
                    .tabs
                    .tabs()
                    .iter()
                    .zip(tab_titles.iter())
                    .filter(|(t, _)| !t.is_viewer())
                    .map(|(t, title)| TabItem {
                        id: t.id,
                        title: title.as_str(),
                        icon: tab_icon(t),
                        brand: t.brand(),
                        activity: shown_activity(t),
                        attention: t.attention,
                        active: Some(t.id) == current_session,
                        renaming: renaming.and_then(|(rid, rtxt)| (rid == t.id).then_some(rtxt)),
                        // Every group is in the strip, under its name when
                        // there are several.
                        group: group_heads
                            .iter()
                            .filter(|_| group_heads.len() > 1)
                            .find(|(first, ..)| *first == t.id)
                            .map(|(_, id, name, _)| topbar::TabGroup {
                                id: *id,
                                name,
                                active: Some(*id) == active_group,
                            }),
                    })
                    .collect();
                let tab_bar_opacity = self.ui_state.anims.value(
                    AnimKey::TabBarOpacity,
                    if tabs_visible { 1.0 } else { 0.0 },
                    now,
                );
                let topbar_params = TopbarParams {
                    title: &bar_title,
                    tabs: &tab_items,
                    tab_bar_opacity,
                    dragging_tab: self.tab_drag.as_ref().filter(|d| d.active).map(|d| d.id),
                    drag_x: self
                        .tab_drag
                        .as_ref()
                        .filter(|d| d.active)
                        .map(|d| d.x - d.grab),
                    now,
                    window_buttons,
                    menu_open: self.app_menu.is_some(),
                    remote_live: remote_name.is_some(),
                    menu_tip: &self.nav_tooltips.app_menu,
                    update: update_label.as_deref(),
                };
                #[cfg(windows)]
                if let Some(snap) = &self.snap {
                    let bar = Rect::new(0.0, 0.0, viewport.w, work_insets.top);
                    let max = topbar_params
                        .window_buttons
                        .map(|_| chrome::window_buttons(bar)[1].1)
                        .unwrap_or_default();
                    snap.set_button(max);
                }
                if self.solo.is_none() {
                    topbar::render_topbar(
                        &topbar_params,
                        &mut self.tab_bar,
                        &mut self.ui_state,
                        &self.settings.theme,
                        viewport.w,
                        work_insets.top,
                        ui_scale,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &mut hits,
                    );
                }
                if let Some(kind) = self.solo {
                    let tab = self.tabs.active();
                    let (icon, brand, back) = match kind {
                        detach_ui::DetachKind::Tools => (
                            Icon::Files,
                            None,
                            WidgetId::PanelClose(SidebarSection::Files),
                        ),
                        detach_ui::DetachKind::Tab(id) => (
                            tab.map_or(Icon::Terminal, tab_icon),
                            tab.filter(|t| !t.is_viewer()).and_then(Tab::brand),
                            WidgetId::Pane(id, crate::ui::mosaic::PanePart::Detach),
                        ),
                    };
                    let bar = Rect::new(0.0, 0.0, viewport.w, work_insets.top);
                    let mut p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    crate::ui::window_bar::render(
                        &mut p,
                        &self.ui_state,
                        &mut hits,
                        &crate::ui::window_bar::WindowBar {
                            title: &self.title,
                            icon,
                            brand,
                            focused: self.window_focused,
                            back,
                            buttons: window_buttons,
                        },
                        bar,
                    );
                }
                let tab_cwds: Vec<Option<String>> = self
                    .tabs
                    .tabs()
                    .iter()
                    .map(|t| {
                        t.cwd
                            .as_deref()
                            .map(|p| statusbar::abbreviate_cwd(p, self.home_dir.as_deref(), 28))
                    })
                    .collect();
                let sidebar_items: Vec<SidebarTabItem<'_>> = self
                    .tabs
                    .tabs()
                    .iter()
                    .zip(tab_titles.iter())
                    .zip(tab_cwds.iter())
                    .filter(|((t, _), _)| !t.is_viewer())
                    .map(|((t, title), cwd_short)| SidebarTabItem {
                        id: t.id,
                        title: title.as_str(),
                        cwd: cwd_short.as_deref(),
                        git_branch: t.git_status.as_ref().map(|g| g.branch.as_str()),
                        git_dirty: t.git_status.as_ref().is_some_and(|g| g.dirty),
                        icon: tab_icon(t),
                        brand: t.brand(),
                        activity: shown_activity(t),
                        attention: t.attention,
                        active: Some(t.id) == active_id,
                        renaming: renaming.and_then(|(rid, rtxt)| (rid == t.id).then_some(rtxt)),
                        group_head: None,
                    })
                    .filter(|item| {
                        // A session shows for its name, or for a file's.
                        self.sidebar.matches(item.title, item.cwd, item.git_branch)
                            || session_windows.iter().any(|w| {
                                w.owner == Some(item.id)
                                    && self.sidebar.matches(&w.title, None, None)
                            })
                    })
                    .collect();
                // A header over each group's first row.
                let mut sidebar_items = sidebar_items;
                {
                    let mut last = None;
                    for item in &mut sidebar_items {
                        let group = self.tabs.get(item.id).map(|t| t.group);
                        if group != last
                            && let Some(g) = group
                            && let Some((_, _, name, count)) = group_heads.iter().find(|h| h.1 == g)
                        {
                            item.group_head = Some(crate::ui::sidebar::GroupHead {
                                id: g,
                                name,
                                count: *count,
                                active: Some(g) == active_group,
                            });
                        }
                        last = group;
                    }
                }
                // Groups left with files only: their headers.
                let window_groups: Vec<crate::ui::sidebar::GroupHead<'_>> = self
                    .groups
                    .iter()
                    .filter(|g| {
                        session_windows
                            .iter()
                            .any(|w| w.owner.is_none() && w.group == g.id)
                    })
                    .map(|g| crate::ui::sidebar::GroupHead {
                        id: g.id,
                        name: &g.name,
                        count: 0,
                        active: Some(g.id) == active_group,
                    })
                    .collect();
                // The tools tabs' shortcuts and the local servers count.
                let tools_tips = [
                    Action::ToggleFiles,
                    Action::OpenChanges,
                    Action::ToggleProjectPanel,
                    Action::ToggleApiPanel,
                    #[cfg(feature = "sql")]
                    Action::ToggleSqlPanel,
                    Action::OpenBrowser,
                ]
                .map(|a| {
                    self.settings
                        .keymap
                        .combo_label(a, crate::bindings::Platform::current())
                        .unwrap_or_default()
                });
                let tools_servers = self.tabs.active().map_or(0, |t| t.ports.live());
                let new_group_tip = match self
                    .settings
                    .keymap
                    .combo_label(Action::NewGroup, crate::bindings::Platform::current())
                {
                    Some(keys) => format!("New group ({keys})"),
                    None => "New group".to_owned(),
                };
                // The side panels (v0.16.0): left ones from the window's
                // left edge, right ones from its right edge, each side
                // clipped to its animated width.
                // The tools panel's rectangles belong to its own window
                // while it has one (v0.19.0).
                if self.solo.is_none() {
                    self.sidebar.begin_sessions_frame();
                }
                if !tools_away {
                    self.sidebar.begin_tools_frame();
                }
                self.panel_rects.clear();
                {
                    use crate::ui::dock::DockSide;
                    let top = work_insets.top;
                    let h = (viewport.h - top).max(0.0);
                    let sides = [
                        (
                            DockSide::Left,
                            &left_panels,
                            Rect::new(0.0, top, work_insets.left, h),
                        ),
                        (
                            DockSide::Right,
                            &right_panels,
                            Rect::new(viewport.w - right_panels_px, top, right_panels_px, h),
                        ),
                    ];
                    for (side, panels, clip) in sides {
                        let mut edge = match side {
                            DockSide::Left => 0.0,
                            DockSide::Right => viewport.w,
                        };
                        for &(section, width) in panels.iter() {
                            let w = (width * ui_scale).round();
                            let rect = match side {
                                DockSide::Left => {
                                    let r = Rect::new(edge, top, w, h);
                                    edge += w;
                                    r
                                }
                                DockSide::Right => {
                                    edge -= w;
                                    Rect::new(edge, top, w, h)
                                }
                            };
                            self.panel_rects.push((section, rect));
                            let scm_ai = ai_ui::ai_button_for(
                                self.ai_generating.is_some(),
                                &self.settings.config.source_control.ai.model,
                                self.ai_key_status.as_ref(),
                            );
                            let scm_busy: Vec<_> =
                                self.scm_pending.iter().map(|p| p.target.clone()).collect();
                            let scm_busy_label = self
                                .scm_pending
                                .iter()
                                .find(|p| {
                                    matches!(
                                        p.target,
                                        crate::ui::scm::ScmTarget::Commit
                                            | crate::ui::scm::ScmTarget::Sync
                                    )
                                })
                                .map(|p| p.label);
                            let params = SidebarParams {
                                tabs: &sidebar_items,
                                windows: &session_windows,
                                window_groups: &window_groups,
                                section,
                                rect,
                                side,
                                clip,
                                dragging_tab: self
                                    .sidebar_tab_drag
                                    .as_ref()
                                    .filter(|d| d.active)
                                    .map(|d| d.id),
                                drag_y: self
                                    .sidebar_tab_drag
                                    .as_ref()
                                    .filter(|d| d.active)
                                    .map(|d| d.y - d.grab),
                                search_focused: matches!(self.prompt, Prompt::SidebarSearch)
                                    && self.sidebar.section == section,
                                sections: sidebar_sections,
                                scm_focused: matches!(self.prompt, Prompt::ScmList),
                                project_search_focused: matches!(
                                    self.prompt,
                                    Prompt::ProjectSearch
                                ),
                                scm_busy: &scm_busy,
                                scm_busy_label,
                                scm_message_focused: matches!(self.prompt, Prompt::ScmMessage),
                                scm_info: self.repo_info.as_ref(),
                                scm_ai: &scm_ai,
                                changes: match (&self.changes, self.changes_answered) {
                                    (_, false) => ScmView::Unknown,
                                    (None, true) => ScmView::NotRepo,
                                    (Some(changes), true) => ScmView::Repo(changes),
                                },
                                changes_count: self.changes.as_ref().map_or(0, |c| c.files.len()),
                                merged: self.dock.merged,
                                tools: (section == SidebarSection::Files).then_some(self.tools_tab),
                                detached: self.solo == Some(detach_ui::DetachKind::Tools),
                                tools_tips: std::array::from_fn(|i| tools_tips[i].as_str()),
                                search_tip: &self.nav_tooltips.project_search,
                                api_focused: matches!(self.prompt, Prompt::ApiTree),
                                #[cfg(feature = "sql")]
                                sql_focused: matches!(self.prompt, Prompt::SqlTree),
                                servers_count: tools_servers,
                                alerts_count,
                                sessions_tip: &self.nav_tooltips.sessions,
                                new_group_tip: &new_group_tip,
                                now,
                            };
                            let panel_zoom = match params.section {
                                SidebarSection::Sessions => {
                                    self.settings.config.layout.sessions_zoom
                                }
                                _ => self.settings.config.layout.tools_zoom,
                            };
                            sidebar::render_panel(
                                &params,
                                &mut self.sidebar,
                                &mut self.ui_state,
                                &self.settings.theme,
                                ui_scale * panel_zoom,
                                renderer,
                                &mut self.text_cache,
                                &mut self.ui_draw,
                                &mut hits,
                            );
                        }
                    }
                }
                if tools_solo {
                    // The window's own border resizes it.
                    hits.retain(|h| !matches!(h.id, WidgetId::PanelResize(_)));
                }
                // The status line, under the terminal between the panels.
                let status_rect = Rect::new(
                    work_insets.left,
                    viewport.h - statusbar_h_px,
                    (viewport.w - work_insets.left - work_insets.right).max(0.0),
                    statusbar_h_px,
                );
                if self.solo.is_none() {
                    statusbar::render_statusbar(
                        active_profile,
                        profile_name,
                        cwd_path,
                        self.home_dir.as_deref(),
                        git_status,
                        self.scm_pending
                            .iter()
                            .find(|p| !p.label.is_empty())
                            .map(|p| {
                                (
                                    p.label,
                                    self.scm_pending.iter().any(|p| p.network.is_some()),
                                )
                            }),
                        self.settings
                            .config
                            .ui
                            .show_app_usage
                            .then_some(self.app_usage)
                            .flatten(),
                        self.tabs
                            .active()
                            .and_then(|t| t.session.ssh())
                            .map_or(0, |ssh| ssh.forwards.len()),
                        &self.settings.config.layout.status_bar.items,
                        &self.settings.theme,
                        status_rect,
                        ui_scale,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &mut hits,
                        self.ui_state.hovered,
                    );
                }
                // The browser panel (docked under the floats) and the
                // floating panels, the front one last (SPEC 14).
                self.browser_layout = Default::default();
                self.explorer_float_rect = Rect::default();
                let browser_docked =
                    browser_shown && self.browser.mode == crate::ui::float::PanelMode::Docked;
                let order = if self.float_front == crate::ui::float::PanelKind::Browser {
                    [
                        crate::ui::float::PanelKind::Explorer,
                        crate::ui::float::PanelKind::Browser,
                    ]
                } else {
                    [
                        crate::ui::float::PanelKind::Browser,
                        crate::ui::float::PanelKind::Explorer,
                    ]
                };
                let draw_order: Vec<(crate::ui::float::PanelKind, Option<Rect>)> =
                    std::iter::once((
                        crate::ui::float::PanelKind::Browser,
                        (browser_docked && !self.sidebar.tools_body.is_empty())
                            .then_some(self.sidebar.tools_body),
                    ))
                    .chain(order.into_iter().map(|kind| match kind {
                        crate::ui::float::PanelKind::Browser => (kind, browser_float_px),
                        crate::ui::float::PanelKind::Explorer => (kind, explorer_float_px),
                    }))
                    .collect();
                for (kind, rect) in draw_order {
                    let Some(rect) = rect else {
                        continue;
                    };
                    self.ui_draw.finish_layer();
                    match kind {
                        crate::ui::float::PanelKind::Browser => {
                            let mut p = Painter::new(
                                renderer,
                                &mut self.text_cache,
                                &mut self.ui_draw,
                                &self.settings.theme,
                                ui_scale,
                            );
                            let params = crate::ui::browser_panel::BrowserParams {
                                state: &self.browser,
                                servers: &browser_servers,
                                area: rect,
                                embedded: self.browser.mode == crate::ui::float::PanelMode::Docked,
                            };
                            self.browser_layout = crate::ui::browser_panel::render_browser(
                                &mut p,
                                &params,
                                &self.ui_state,
                                &mut hits,
                                viewport,
                            );
                        }
                        crate::ui::float::PanelKind::Explorer => {
                            let scm_ai = ai_ui::ai_button_for(
                                self.ai_generating.is_some(),
                                &self.settings.config.source_control.ai.model,
                                self.ai_key_status.as_ref(),
                            );
                            let scm_busy: Vec<_> =
                                self.scm_pending.iter().map(|p| p.target.clone()).collect();
                            let scm_busy_label = self
                                .scm_pending
                                .iter()
                                .find(|p| {
                                    matches!(
                                        p.target,
                                        crate::ui::scm::ScmTarget::Commit
                                            | crate::ui::scm::ScmTarget::Sync
                                    )
                                })
                                .map(|p| p.label);
                            let params = SidebarParams {
                                tabs: &[],
                                windows: &[],
                                window_groups: &[],
                                section: SidebarSection::Files,
                                rect,
                                side: crate::ui::dock::DockSide::Left,
                                clip: viewport,
                                dragging_tab: None,
                                drag_y: None,
                                search_focused: matches!(self.prompt, Prompt::FloatSearch),
                                sections: &[SidebarSection::Files, SidebarSection::Changes],
                                scm_focused: matches!(self.prompt, Prompt::ScmList),
                                project_search_focused: matches!(
                                    self.prompt,
                                    Prompt::ProjectSearch
                                ),
                                scm_busy: &scm_busy,
                                scm_busy_label,
                                scm_message_focused: matches!(self.prompt, Prompt::ScmMessage),
                                scm_info: self.repo_info.as_ref(),
                                scm_ai: &scm_ai,
                                changes: match (&self.changes, self.changes_answered) {
                                    (_, false) => ScmView::Unknown,
                                    (None, true) => ScmView::NotRepo,
                                    (Some(changes), true) => ScmView::Repo(changes),
                                },
                                changes_count: self.changes.as_ref().map_or(0, |c| c.files.len()),
                                merged: false,
                                tools: None,
                                detached: false,
                                tools_tips: [""; sidebar::TOOLS_TABS],
                                search_tip: &self.nav_tooltips.project_search,
                                api_focused: false,
                                #[cfg(feature = "sql")]
                                sql_focused: false,
                                servers_count: 0,
                                alerts_count: 0,
                                sessions_tip: "",
                                new_group_tip: "",
                                now,
                            };
                            sidebar::render_explorer_float(
                                &params,
                                &mut self.sidebar,
                                &mut self.ui_state,
                                &self.settings.theme,
                                ui_scale,
                                renderer,
                                &mut self.text_cache,
                                &mut self.ui_draw,
                                &mut hits,
                                rect,
                                viewport,
                            );
                            self.explorer_float_rect = rect;
                        }
                    }
                    self.ui_draw.finish_layer();
                }
                if let crate::shutdown::ShutdownState::Stopping { busy, .. } = &self.shutdown {
                    let mut p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    Self::draw_shutdown_strip(&mut p, viewport, statusbar_h_px, busy.len());
                }
                if let Some(state) = &mut self.settings_ui {
                    // The terminals' place, between the side panels, as the
                    // Stats view (v0.19.0): the top bar, the panels and the
                    // status line stay in use.
                    let settings_area = Rect::new(
                        work_insets.left,
                        work_insets.top,
                        (viewport.w - work_insets.left - work_insets.right).max(0.0),
                        (viewport.h - work_insets.top - work_insets.bottom).max(0.0),
                    );
                    // The SSH page reads `~/.ssh/config` when it shows
                    // (SPEC 36).
                    if state.page == SettingsPage::Ssh && !state.ssh.requested {
                        state.ssh.requested = true;
                        crate::ssh::spawn_scan(
                            self.settings.config.ssh.clone(),
                            self.home_dir.clone(),
                            self.proxy.clone(),
                        );
                    }
                    render_settings(
                        state,
                        &settings_ctx,
                        &self.ui_state,
                        &self.settings.theme,
                        settings_area,
                        ui_scale,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &mut hits,
                    );
                    let mut p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    let content = state.content_rect;
                    let metrics = ScrollMetrics {
                        content: content.h + state.max_scroll,
                        view: content.h,
                        offset: state.scroll,
                    };
                    self.scrollbars
                        .draw(&mut p, ScrollTarget::Settings, content, metrics, now);
                }
                // The bars of the SSH tabs that are not connected (SPEC 36),
                // away from the cursor so the last message stays readable.
                if self.settings_ui.is_none()
                    && !matches!(self.prompt, Prompt::Stats(_) | Prompt::Welcome(_))
                {
                    for pane in &self.mosaic.panes {
                        let Some(tab) = self.tabs.get(pane.id) else {
                            continue;
                        };
                        let Some(ssh) = tab.session.ssh().filter(|_| tab.view.is_terminal()) else {
                            continue;
                        };
                        let Some(bar) = ssh_ui::bar_for(ssh.state(), &ssh.target.host) else {
                            continue;
                        };
                        let low = {
                            use alacritty_terminal::grid::Dimensions;
                            let term = tab.session.term().lock();
                            term.grid().cursor.point.line.0 as usize * 2 >= term.screen_lines()
                        };
                        self.ui_draw.finish_layer();
                        let mut p = Painter::new(
                            renderer,
                            &mut self.text_cache,
                            &mut self.ui_draw,
                            &self.settings.theme,
                            ui_scale,
                        );
                        ssh_ui::draw_bar(
                            &mut p,
                            &self.ui_state,
                            &mut hits,
                            pane.id,
                            &bar,
                            pane.content,
                            low,
                        );
                    }
                }
                // The handle under the pointer, over the panels it parts and
                // under every menu and dialog.
                let handle = self.ui_state.pressed.or(self.ui_state.hovered);
                if let Some(id) = handle.filter(|id| id.is_resize_handle())
                    && let Some(rect) = hits.iter().rev().find(|h| h.id == id).map(|h| h.rect)
                {
                    self.ui_draw.finish_layer();
                    let mut p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    crate::ui::widgets::resize_handle(&mut p, rect, viewport);
                    self.ui_draw.finish_layer();
                }
                if self.solo.is_none() {
                    render_toasts(
                        &self.toasts,
                        &self.ui_state,
                        &self.settings.theme,
                        Rect::new(
                            0.0,
                            0.0,
                            (viewport.w - work_insets.right).max(1.0),
                            viewport.h,
                        ),
                        work_insets.bottom,
                        ui_scale,
                        now,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &mut hits,
                    );
                }
                if let Prompt::BrowserMenu(menu) = &mut self.prompt {
                    let urls = self
                        .tabs
                        .active()
                        .map(|t| t.ports.urls.clone())
                        .unwrap_or_default();
                    let from = self.ui_draw.mark();
                    crate::ui::browser_menu::render_browser_menu(
                        menu,
                        &urls,
                        &self.ui_state,
                        &self.settings.theme,
                        viewport,
                        ui_scale,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &mut hits,
                    );
                    overlay_drawn = Some((OverlayKind::ContextMenu, from, self.ui_draw.mark()));
                }
                if let Prompt::ContextMenu(menu) = &mut self.prompt {
                    let from = self.ui_draw.mark();
                    crate::ui::context_menu::render_context_menu(
                        &mut menu.menu,
                        &self.ui_state,
                        &self.settings.theme,
                        viewport,
                        ui_scale,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &mut hits,
                    );
                    overlay_drawn = Some((OverlayKind::ContextMenu, from, self.ui_draw.mark()));
                }
                if let Prompt::Forwards(menu) = &mut self.prompt {
                    let ssh = self.tabs.get(menu.tab).and_then(|t| t.session.ssh());
                    if let Some(ssh) = ssh {
                        let stale = ssh_ui::forwards_changed(&self.settings.config, ssh);
                        let from = self.ui_draw.mark();
                        crate::ui::forwards_menu::render(
                            menu,
                            &ssh.forwards,
                            stale,
                            &self.ui_state,
                            &self.settings.theme,
                            viewport,
                            ui_scale,
                            renderer,
                            &mut self.text_cache,
                            &mut self.ui_draw,
                            &mut hits,
                        );
                        overlay_drawn = Some((OverlayKind::ContextMenu, from, self.ui_draw.mark()));
                    }
                }
                if let Prompt::ProfileMenu(menu) = &mut self.prompt {
                    let from = self.ui_draw.mark();
                    profile_menu::render_profile_menu(
                        menu,
                        &self.ui_state,
                        &self.settings.theme,
                        viewport,
                        ui_scale,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &mut hits,
                    );
                    overlay_drawn = Some((OverlayKind::ProfileMenu, from, self.ui_draw.mark()));
                }
                if let Prompt::HistorySearch(state) = &mut self.prompt {
                    let from = self.ui_draw.mark();
                    let bounds = Rect::new(
                        insets.left,
                        insets.top,
                        (viewport.w - insets.left - insets.right).max(0.0),
                        (self.editor_area.y - insets.top).max(0.0),
                    );
                    render_history_search(
                        state,
                        self.suggest.history(),
                        unix_secs(std::time::SystemTime::now()),
                        self.editor_area,
                        bounds,
                        &self.ui_state,
                        &self.settings.theme,
                        ui_scale,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &mut hits,
                    );
                    {
                        let mut p = Painter::new(
                            renderer,
                            &mut self.text_cache,
                            &mut self.ui_draw,
                            &self.settings.theme,
                            ui_scale,
                        );
                        let row_h = p.s(design::metric_row_compact_h());
                        let metrics = row_metrics(
                            state.results_len(),
                            crate::ui::history_search::MAX_VISIBLE_ROWS,
                            state.scroll,
                            row_h,
                        );
                        self.scrollbars.draw(
                            &mut p,
                            ScrollTarget::HistorySearch,
                            state.rect,
                            metrics,
                            now,
                        );
                    }
                    overlay_drawn = Some((OverlayKind::HistorySearch, from, self.ui_draw.mark()));
                }
                if let Prompt::Stats(state) = &mut self.prompt {
                    let from = self.ui_draw.mark();
                    let wall = std::time::SystemTime::now();
                    let data = StatsData {
                        stats: &self.stats,
                        ai: self.ai_stats.as_ref(),
                        ai_scanning: self.ai_scanning,
                        home: self.home_dir.as_deref(),
                        now_secs: i64::try_from(unix_secs(wall)).unwrap_or(i64::MAX),
                        offset: crate::localtime::local_offset_secs(wall),
                    };
                    // The terminal's place, between the side panels.
                    let stats_area = Rect::new(
                        work_insets.left,
                        work_insets.top,
                        (viewport.w - work_insets.left - work_insets.right).max(0.0),
                        (viewport.h - work_insets.top).max(0.0),
                    );
                    render_stats_panel(
                        state,
                        &data,
                        hovered_widget,
                        &self.settings.theme,
                        stats_area,
                        ui_scale,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &mut hits,
                    );
                    {
                        let mut p = Painter::new(
                            renderer,
                            &mut self.text_cache,
                            &mut self.ui_draw,
                            &self.settings.theme,
                            ui_scale,
                        );
                        let metrics = ScrollMetrics {
                            content: state.body_rect.h + state.max_scroll,
                            view: state.body_rect.h,
                            offset: state.scroll,
                        };
                        self.scrollbars.draw(
                            &mut p,
                            ScrollTarget::Stats,
                            state.body_rect,
                            metrics,
                            now,
                        );
                    }
                    overlay_drawn = Some((OverlayKind::Stats, from, self.ui_draw.mark()));
                }
                if let Prompt::BranchPicker(picker) = &mut self.prompt {
                    crate::ui::scm::branch_picker::render_picker(
                        picker,
                        &self.ui_state,
                        &self.settings.theme,
                        viewport,
                        ui_scale,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &mut hits,
                    );
                }
                if let Prompt::Palette(palette) = &mut self.prompt {
                    let from = self.ui_draw.mark();
                    palette::render_palette(
                        palette,
                        &self.ui_state,
                        &self.settings.theme,
                        viewport,
                        ui_scale,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &mut hits,
                    );
                    {
                        let mut p = Painter::new(
                            renderer,
                            &mut self.text_cache,
                            &mut self.ui_draw,
                            &self.settings.theme,
                            ui_scale,
                        );
                        let row_h = p.s(design::metric_row_h());
                        let metrics = row_metrics(
                            palette.filtered.len(),
                            palette::MAX_VISIBLE_ROWS,
                            palette.scroll,
                            row_h,
                        );
                        self.scrollbars.draw(
                            &mut p,
                            ScrollTarget::Palette,
                            palette.list_rect,
                            metrics,
                            now,
                        );
                    }
                    overlay_drawn = Some((OverlayKind::Palette, from, self.ui_draw.mark()));
                }
                if let Prompt::Welcome(state) = &mut self.prompt {
                    let from = self.ui_draw.mark();
                    render_welcome(
                        state,
                        &self.ui_state,
                        &self.settings.theme,
                        viewport,
                        ui_scale,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &mut hits,
                    );
                    overlay_drawn = Some((OverlayKind::Welcome, from, self.ui_draw.mark()));
                }
                if let Prompt::CloseConfirm(dialog) = &self.prompt {
                    self.ui_draw.finish_layer();
                    let mut p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    crate::ui::close_dialog::render(
                        &mut p,
                        &self.ui_state,
                        &mut hits,
                        viewport,
                        dialog,
                    );
                }
                // «Sized for iPhone», and the indicator of a window without
                // a title bar.
                if let Some(name) = &remote_name
                    && (self.solo.is_some() || phone_sized.is_some())
                {
                    self.ui_draw.finish_layer();
                    let fallback = Rect::new(
                        insets.left,
                        insets.top,
                        (viewport.w - insets.left - insets.right).max(0.0),
                        (viewport.h - insets.top - insets.bottom).max(0.0),
                    );
                    let mut p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    let shown = self.tabs.active().map(|t| t.group);
                    let sized = phone_sized
                        .and_then(|id| self.tabs.get(id))
                        .filter(|t| Some(t.group) == shown);
                    if let Some(tab) = sized {
                        let area = self
                            .mosaic
                            .panes
                            .iter()
                            .find(|pane| pane.id == tab.id)
                            .map_or(fallback, |pane| pane.content);
                        remote_ui::draw_chip(
                            &mut p,
                            &self.ui_state,
                            &mut hits,
                            area,
                            &format!("Sized for {name}"),
                            "Take back",
                            WidgetId::RemoteTakeBack,
                        );
                    } else if self.solo.is_some() {
                        remote_ui::draw_chip(
                            &mut p,
                            &self.ui_state,
                            &mut hits,
                            fallback,
                            name,
                            "Remote",
                            WidgetId::RemoteIndicator,
                        );
                    }
                }
                if let Prompt::RemoteConfirm(dialog) = &self.prompt {
                    self.ui_draw.finish_layer();
                    let mut p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    crate::ui::confirm_dialog::render(
                        &mut p,
                        &self.ui_state,
                        &mut hits,
                        viewport,
                        dialog,
                    );
                }
                if let Prompt::KillConfirm(dialog) = &self.prompt {
                    self.ui_draw.finish_layer();
                    let mut p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    crate::ui::confirm_dialog::render(
                        &mut p,
                        &self.ui_state,
                        &mut hits,
                        viewport,
                        dialog,
                    );
                }
                if let Prompt::ScmConfirm(dialog) = &self.prompt {
                    self.ui_draw.finish_layer();
                    let mut p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    crate::ui::confirm_dialog::render(
                        &mut p,
                        &self.ui_state,
                        &mut hits,
                        viewport,
                        dialog,
                    );
                }
                if let Prompt::FilesConfirm(dialog) = &self.prompt {
                    self.ui_draw.finish_layer();
                    let mut p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    crate::ui::confirm_dialog::render(
                        &mut p,
                        &self.ui_state,
                        &mut hits,
                        viewport,
                        dialog,
                    );
                }
                if let Prompt::ApiConfirm(dialog) = &self.prompt {
                    self.ui_draw.finish_layer();
                    let mut p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    crate::ui::confirm_dialog::render(
                        &mut p,
                        &self.ui_state,
                        &mut hits,
                        viewport,
                        dialog,
                    );
                }
                #[cfg(feature = "sql")]
                if let Prompt::SqlConfirm(dialog) = &self.prompt {
                    self.ui_draw.finish_layer();
                    let mut p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    crate::ui::confirm_dialog::render(
                        &mut p,
                        &self.ui_state,
                        &mut hits,
                        viewport,
                        dialog,
                    );
                }
                #[cfg(feature = "sql")]
                if let Prompt::SqlPassword(dialog) = &self.prompt {
                    self.ui_draw.finish_layer();
                    let mut p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    crate::ui::sql::dialog::draw(
                        &mut p,
                        dialog,
                        &self.ui_state,
                        &mut hits,
                        viewport,
                    );
                }
                if let Prompt::SettingsMenu(menu) = &mut self.prompt {
                    self.ui_draw.finish_layer();
                    let from = self.ui_draw.mark();
                    crate::ui::context_menu::render_context_menu(
                        &mut menu.menu,
                        &self.ui_state,
                        &self.settings.theme,
                        viewport,
                        ui_scale,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &mut hits,
                    );
                    overlay_drawn = Some((OverlayKind::ContextMenu, from, self.ui_draw.mark()));
                }
                #[cfg(feature = "sql")]
                if let Prompt::SqlMenu(menu) = &mut self.prompt {
                    self.ui_draw.finish_layer();
                    let from = self.ui_draw.mark();
                    crate::ui::context_menu::render_context_menu(
                        &mut menu.menu,
                        &self.ui_state,
                        &self.settings.theme,
                        viewport,
                        ui_scale,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &mut hits,
                    );
                    overlay_drawn = Some((OverlayKind::ContextMenu, from, self.ui_draw.mark()));
                }
                let api_dialog = match &mut self.prompt {
                    Prompt::ApiDialog(d) => Some(d),
                    _ => self.api_dialog_behind.as_mut(),
                };
                if let Some(d) = api_dialog {
                    self.ui_draw.finish_layer();
                    let mut p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    crate::ui::api::environments::draw(
                        &mut p,
                        &mut d.dialog,
                        &self.ui_state,
                        &mut hits,
                        viewport,
                    );
                }
                if let Prompt::ApiMenu(menu) = &mut self.prompt {
                    self.ui_draw.finish_layer();
                    let from = self.ui_draw.mark();
                    crate::ui::context_menu::render_context_menu(
                        &mut menu.menu,
                        &self.ui_state,
                        &self.settings.theme,
                        viewport,
                        ui_scale,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &mut hits,
                    );
                    overlay_drawn = Some((OverlayKind::ContextMenu, from, self.ui_draw.mark()));
                }
                if let Prompt::EditorConfirm(dialog) = &self.prompt {
                    self.ui_draw.finish_layer();
                    let mut p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    crate::ui::confirm_dialog::render(
                        &mut p,
                        &self.ui_state,
                        &mut hits,
                        viewport,
                        dialog,
                    );
                }
                if let Some(menu) = &mut self.app_menu {
                    self.ui_draw.finish_layer();
                    let from = self.ui_draw.mark();
                    crate::ui::context_menu::render_context_menu(
                        menu,
                        &self.ui_state,
                        &self.settings.theme,
                        viewport,
                        ui_scale,
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &mut hits,
                    );
                    overlay_drawn = Some((OverlayKind::ContextMenu, from, self.ui_draw.mark()));
                }
                self.overlay_motion.frame(
                    overlay_drawn,
                    &mut self.ui_draw,
                    &mut self.ui_state.anims,
                    ui_scale,
                    now,
                );
                if let Some((zone, hot)) = drop_zone {
                    self.ui_draw.finish_layer();
                    let mut p = Painter::new(
                        renderer,
                        &mut self.text_cache,
                        &mut self.ui_draw,
                        &self.settings.theme,
                        ui_scale,
                    );
                    let t = *p.tokens();
                    let fill = if hot {
                        crate::ui::layout::rgba(t.accent_soft, 1.0)
                    } else {
                        crate::ui::layout::rgba(t.surface, 0.92)
                    };
                    let line = if hot {
                        crate::ui::layout::rgba(t.accent, 1.0)
                    } else {
                        crate::ui::layout::rgba(t.border, 1.0)
                    };
                    let radius = p.s(crate::ui::design::radius_lg());
                    p.rect(zone, fill, Some(line), radius, viewport);
                    let label = p.styled(
                        "Drop here to dock",
                        crate::ui::design::LABEL_STRONG,
                        Some(zone.w),
                    );
                    let fg = p.fg(1.0);
                    p.emit_centered_y(
                        &label,
                        zone.x + ((zone.w - label.width) * 0.5).floor(),
                        zone.y,
                        zone.h,
                        fg,
                        viewport,
                    );
                }
                let hover_moved = self.ui_state.set_hits(hits, now);
                crate::ui::render_tooltip(
                    &mut self.ui_state,
                    &self.settings.theme,
                    viewport,
                    ui_scale,
                    now,
                    renderer,
                    &mut self.text_cache,
                    &mut self.ui_draw,
                );
                if let Some(run) = self.bench.as_ref().and_then(|r| r.files.as_ref()) {
                    run.draw_image(&mut self.ui_draw, viewport);
                }
                if let Err(RenderError::OutOfMemory) = renderer.render(&mut self.ui_draw) {
                    log::error!("GPU out of memory, exiting");
                    event_loop.exit();
                }
                if self.solo.is_none() {
                    self.after_present(event_loop);
                }
                self.dispatch_markdown_requests();
                if hover_moved {
                    // The layout moved under a still pointer: draw the hover
                    // where it is now.
                    self.schedule_redraw();
                }
                if let Some(opened) = self.settings_ui.as_mut().and_then(|s| s.opened_at.take()) {
                    log::debug!(
                        "settings opened in {} ms",
                        opened.elapsed().as_secs_f64() * 1000.0
                    );
                }
            }
            _ => {}
        }
    }
}

/// The dot of a tab: an SSH one that is still connecting has its own.
fn shown_activity(tab: &Tab) -> TabActivity {
    match tab.session.ssh() {
        Some(ssh) if ssh.state() == crate::ssh::session::SshState::Connecting => {
            TabActivity::Connecting
        }
        _ => tab.activity,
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

    #[test]
    fn empty_title_falls_back_to_app_name() {
        assert_eq!(window_title(""), "xlr8");
        assert_eq!(window_title("hola"), "hola");
        assert_eq!(window_title(" "), " ");
    }

    #[test]
    fn refresh_interval_defaults_to_60_hz() {
        let expected = Duration::from_secs_f64(1.0 / 60.0);
        assert_eq!(refresh_interval(None), expected);
        assert_eq!(refresh_interval(Some(0)), expected);
        assert_eq!(
            refresh_interval(Some(144_000)),
            Duration::from_secs_f64(1.0 / 144.0)
        );
    }

    #[test]
    fn frame_deadline_defers_only_within_interval() {
        let interval = Duration::from_millis(16);
        let start = Instant::now();
        assert_eq!(frame_deadline(start, None, interval), None);
        assert_eq!(
            frame_deadline(start + Duration::from_millis(5), Some(start), interval),
            Some(start + interval)
        );
        assert_eq!(
            frame_deadline(start + interval, Some(start), interval),
            None
        );
        assert_eq!(
            frame_deadline(start + Duration::from_millis(40), Some(start), interval),
            None
        );
    }
}
