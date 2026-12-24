//! Application state and winit event handling.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{
    ElementState, KeyEvent, Modifiers, MouseButton as WinitMouseButton, MouseScrollDelta,
    WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::{Key, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::{CursorIcon, Window, WindowId};

use crate::app_state::AppState;
use crate::bench::{self, BENCH_BYTES, BenchKey, BenchKind, BenchReport, FrameStats};
use crate::input::reach::Reach;
use crate::key_select::{KeySelection, SelectStep};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;

use crate::bindings::{self, Action, Platform};
use crate::blocks::render::{
    BlocksRenderContext, block_output_x, format_duration, render_blocks_sticky,
    render_blocks_surfaces,
};
use crate::blocks::{
    BlockId, BlockMetrics, InputMode, abs_line_to_grid_line, compute_input_mode,
    detect_banner_lines, extract_record_output,
};
use crate::clipboard::{
    ClipboardKind, ClipboardWorker, PASTE_THREAD_BYTES, PasteTarget, line_count, paste_bytes,
};
use crate::config::theme;
use crate::config::{ConfigWarning, Decorations, LayoutMode, Settings};
use crate::editor::highlight::CommandIndex;
use crate::editor::render::{
    EditorRenderContext, compute_editor_height_px, hit_test_line_col, render_editor,
};
use crate::editor::{CompletionItem, CompletionProvider, EditorSnapshot, QuoteOptions};
use crate::editor::{format_for_pty, guard_after_resize, session_history, should_submit};
use crate::event::{TabId, UserEvent};
use crate::git::GitWorker;
use crate::history::stats::{ActiveTimer, Stats};
use crate::history::store::{HistoryStore, StoreEvent};
use crate::history::{FinishedCommand, History, collect_finished, unix_secs};
use crate::input::mouse::{MouseAction, MouseButton, MouseReport, encode_mouse};
use crate::input::{Mods, focus_report, is_modifier_key, key_to_bytes};
use crate::links::{Link, allowed_scheme, link_at};
use crate::pointer::{MULTI_CLICK_MS, PointerState, pixel_to_block_cell, pixel_to_cell};
use crate::renderer::{
    BarStyle, FontParams, Highlights, OverlayBar, ProjectedRow, RenderError, Renderer,
    ViewportInsets, has_damage,
};
use crate::scm::ScmWorker;
use crate::scroll::{WheelAccel, alternate_scroll_bytes};
use crate::search::{SearchState, scroll_delta};
use crate::session::{Launch, TermSession, TermSize};
use crate::shell::detect::RealSystem;
use crate::shell::integration::{build_command, new_nonce};
use crate::shell::profiles::{Profile, detect_all, merge, resolve_startup};
use crate::shell::record::{AbsLine, CommandState};
use crate::suggest::context::analyze as analyze_token;
use crate::suggest::providers::common_insertion;
use crate::suggest::worker::{SuggestWorker, WorkerEvent};
use crate::suggest::{SuggestionEngine, ghost_next_word, navigation_history};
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
use crate::ui::scrollbars::{ScrollTarget, Scrollbars, row_for_offset, row_metrics};
use crate::ui::settings::fields::SettingsPage;
use crate::ui::settings::themes::ThemeFileOp;
use crate::ui::settings::worker::SettingsJob;
use crate::ui::settings::worker::SettingsWorker;
use crate::ui::settings::{Outcome, PageContext, SettingsAction, SettingsState, render_settings};
use crate::ui::sidebar::{self, SidebarParams, SidebarSection, SidebarState, SidebarTabItem};
use crate::ui::state::{FADE_ANIM_DURATION, UiState, WidgetId};

mod ai_ui;
mod api_ui;
mod app_menu;
mod bench_api_ui;
mod bench_remote_ui;
mod bench_ssh_ui;
mod bench_typing;
mod settings_text_ui;
#[cfg(feature = "sql")]
mod sql_ui;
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
use crate::ui::stats::{StatsData, StatsPage, StatsPanelState, render_stats_panel};
use crate::ui::statusbar;
use crate::ui::text::TextCache;
use crate::ui::toast::{ToastKind, ToastManager, render_toasts};
use crate::ui::topbar::{self, TabBarLayout, TabItem, TopbarParams, WindowButtons};
use crate::ui::welcome::{WelcomeState, render_welcome};
use crate::ui::widgets::{Painter, ScrollMetrics};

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

/// State of an `xlr8 --bench` run.
pub struct BenchRun {
    kind: BenchKind,
    /// File dumped through the PTY (`None` in `--bench typing`).
    file: Option<PathBuf>,
    /// When the dump command (or the shell, in `--bench typing`) was spawned.
    started: Option<Instant>,
    /// `Some` in `--bench typing`.
    typing: Option<TypingRun>,
    /// `Some` in `--bench files`.
    files: Option<bench_files::FilesRun>,
    /// `Some` in `--bench session`: the synthetic session (SPEC 14).
    session: Option<crate::bench_session::BenchSession>,
    /// `Some` in `--bench perf` (SPEC 20).
    perf: Option<bench_perf::PerfRun>,
    api: Option<bench_api_ui::ApiRun>,
    project: Option<bench_project_ui::ProjectRun>,
    /// `--bench workspace` (SPEC 35).
    workspace: Option<bench_workspace_ui::WorkspaceRun>,
    /// `--bench sql` (SPEC 37).
    #[cfg(feature = "sql")]
    sql: Option<bench_sql_ui::SqlRun>,
    /// `--bench ssh` (SPEC 36).
    ssh: Option<bench_ssh_ui::SshRun>,
    /// `--bench remote` (SPEC 29).
    remote: Option<bench_remote_ui::RemoteRun>,
}

impl BenchRun {
    pub fn new(kind: BenchKind, file: Option<PathBuf>) -> Self {
        Self {
            kind,
            file,
            started: None,
            typing: (kind == BenchKind::Typing).then(TypingRun::new),
            files: None,
            session: None,
            perf: (kind == BenchKind::Perf).then(bench_perf::PerfRun::new),
            remote: (kind == BenchKind::Remote).then(bench_remote_ui::RemoteRun::new),
            api: None,
            project: None,
            workspace: None,
            #[cfg(feature = "sql")]
            sql: None,
            ssh: (kind == BenchKind::Ssh).then(bench_ssh_ui::SshRun::new),
        }
    }

    /// `--bench project` (SPEC 32): the generated project.
    pub fn with_project(mut self, data: crate::bench_project::ProjectBench) -> Self {
        self.project = Some(bench_project_ui::ProjectRun::new(data));
        self
    }

    /// `--bench sql` (SPEC 37): the generated database.
    #[cfg(feature = "sql")]
    pub fn with_sql(mut self, data: crate::bench_sql::SqlBench) -> Self {
        self.sql = Some(bench_sql_ui::SqlRun::new(data));
        self
    }

    /// `--bench workspace` (SPEC 35): the generated project.
    pub fn with_workspace(mut self, data: crate::bench_project::ProjectBench) -> Self {
        self.workspace = Some(bench_workspace_ui::WorkspaceRun::new(data));
        self
    }

    /// The frames of a viewer window are timed by hand: no terminal grid
    /// starts them.
    fn times_viewer_frames(&self) -> bool {
        #[cfg(feature = "sql")]
        if self.sql.is_some() {
            return true;
        }
        self.api.is_some()
    }

    /// `--bench session`: the synthetic session it restores.
    /// `--bench api` (SPEC 28): the generated project and server.
    pub fn with_api(mut self, data: crate::bench_api::ApiBench) -> Self {
        self.api = Some(bench_api_ui::ApiRun::new(data));
        self
    }

    pub fn with_session(mut self, session: crate::bench_session::BenchSession) -> Self {
        self.session = Some(session);
        self
    }

    /// `--bench files`: the synthetic repository to drive.
    pub fn with_files_repo(mut self, repo: bench::FilesRepo) -> Self {
        self.files = Some(bench_files::FilesRun::new(repo));
        self
    }

    /// Whether the active tab is forced to classic mode: always in the
    /// dump benches, in the classic phase of `--bench typing`, never in
    /// `--bench perf`.
    fn forces_classic(&self) -> bool {
        if self.kind == BenchKind::Perf {
            return false;
        }
        self.typing
            .as_ref()
            .is_none_or(|t| t.phase == TypingPhase::Classic)
    }
}

/// Pause before each `--bench typing` phase, so the shell's startup output
/// and the resize to classic mode settle first.
const TYPING_SETTLE: Duration = Duration::from_secs(1);
/// Pause between a key's frame and the next key in `--bench typing`. Longer
/// than any refresh interval, so frame pacing never delays a key (as with
/// real typing) and the latency reflects xlr8's work, not the pacing.
const TYPING_KEY_GAP: Duration = Duration::from_millis(20);
/// How long `--bench typing` waits for the input editor (shell integration
/// and blocks on) before measuring only classic mode.
const TYPING_EDITOR_TIMEOUT: Duration = Duration::from_secs(15);

/// Phase of `--bench typing`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TypingPhase {
    /// Waiting for the shell prompt to bring up the input editor.
    WaitEditor,
    /// Keys go to the input editor.
    Editor,
    /// Keys go through the PTY and the shell echoes them.
    Classic,
    /// Waiting for the code file and its language server (SPEC 40).
    CodeOpen,
    /// Keys go to the code editor of Files.
    Code,
    /// Nothing is touched: counts frames and CPU.
    CodeIdle,
}

/// State of `xlr8 --bench typing`: keys are injected one at a time, the
/// next one after the previous one is on screen.
struct TypingRun {
    phase: TypingPhase,
    keys: Vec<BenchKey>,
    /// Index of the next key to inject in this phase.
    next: usize,
    /// Arrival of the injected key not yet presented, and whether it is
    /// already in the state the next frame draws (in classic mode, once the
    /// shell's echo was parsed).
    pending: Option<(Instant, bool)>,
    /// When `about_to_wait` acts next: the editor timeout while waiting for
    /// it, the next key afterwards.
    deadline: Option<Instant>,
    editor: FrameStats,
    classic: FrameStats,
    /// The code editor of Files (SPEC 40).
    code: bench_typing::CodeRun,
}

impl TypingRun {
    fn new() -> Self {
        Self {
            phase: TypingPhase::WaitEditor,
            keys: bench::typing_keys(),
            next: 0,
            pending: None,
            deadline: Some(Instant::now() + TYPING_EDITOR_TIMEOUT),
            editor: FrameStats::default(),
            classic: FrameStats::default(),
            code: bench_typing::CodeRun::default(),
        }
    }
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

    /// Opens the settings screen on `page` (SPEC 10). Prompts and popups
    /// close: the screen owns the keyboard and the mouse.
    fn open_settings(&mut self, page: SettingsPage) {
        let now = Instant::now();
        // The Files page lists the detected editors; Extensions lists LSP/linter status.
        self.detect_editors(false);
        self.refresh_extensions_status();
        if matches!(self.prompt, Prompt::Search | Prompt::PasteConfirm(_)) {
            self.show_bar(None);
        }
        if matches!(self.prompt, Prompt::RenameTab { .. }) {
            self.commit_rename_tab();
        }
        self.prompt = Prompt::None;
        self.completion = None;
        self.editor_dragging = false;
        self.panel_resizing = None;
        self.tab_drag = None;
        self.sidebar_tab_drag = None;
        self.sidebar.files.drag = None;
        self.ui_state.pressed = None;
        match &mut self.settings_ui {
            Some(state) => {
                state.select_page(page);
            }
            None => {
                let values = serde_json::to_value(&self.settings.config).unwrap_or_default();
                self.settings_ui = Some(SettingsState::new(page, now, values));
                // Where the OpenRouter key comes from (the keyring may block).
                self.ai_send(crate::ai::worker::AiJob::KeyStatus);
                // Gallery cards and theme names, read off the UI thread.
                if let Some(worker) = &self.settings_worker {
                    worker.send(SettingsJob::LoadThemes);
                    worker.send(SettingsJob::LoadCodeThemes);
                }
            }
        }
        self.ui_state.focused = None;
        self.sync_settings_page();
        self.schedule_redraw();
    }

    /// Closes the settings screen and frees its state; the terminal gets the
    /// keyboard back and redraws what it missed.
    fn close_settings(&mut self) -> bool {
        if let Some(state) = &mut self.settings_ui
            && !state.request_leave(crate::ui::settings::json_page::LeaveIntent::Close)
        {
            // Unsaved config.json: the bar asks first.
            self.schedule_redraw();
            return false;
        }
        if self.settings_ui.take().is_some() {
            self.ui_state.focused = None;
            self.schedule_redraw();
        }
        true
    }

    /// The config.json page needs its text: created on first show and
    /// loaded by `settings-worker`.
    fn sync_settings_page(&mut self) {
        let Some(state) = &mut self.settings_ui else {
            return;
        };
        if state.page == SettingsPage::ConfigJson && state.json.is_none() {
            state.json = Some(crate::ui::settings::json_page::JsonPage::new());
            self.send_settings_job(SettingsJob::LoadConfigText);
        }
    }

    /// Keys while the settings screen is open: nothing reaches the PTY or
    /// the input editor.
    fn settings_key(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) {
        if event.state != ElementState::Pressed {
            return;
        }
        if matches!(self.prompt, Prompt::SettingsMenu(_)) {
            self.settings_menu_key(event);
            return;
        }
        let line = (40.0 * self.effective_ui_scale()).round();
        let mods = Mods::from_winit(&self.modifiers);
        let ctx = self.settings_page_context();
        let Some(state) = &mut self.settings_ui else {
            return;
        };
        if state.capture.is_some() {
            // Keybinding capture: the key without modifiers and the exact
            // modifiers, as the keymap matches them.
            let outcome = state.capture_key(&event.key_without_modifiers(), mods);
            self.run_settings_outcome(outcome, event_loop);
            return;
        }
        let text = event.text.as_ref().map(|t| t.as_str());
        if let Some(outcome) = state.key(&event.logical_key, text, mods, &ctx) {
            self.run_settings_outcome(outcome, event_loop);
            return;
        }
        let Some(state) = &mut self.settings_ui else {
            return;
        };
        let page = (state.content_rect.h * 0.8).max(line);
        let changed = match &event.logical_key {
            Key::Named(NamedKey::Escape) => {
                self.close_settings();
                return;
            }
            Key::Named(NamedKey::Tab) if mods.ctrl() => {
                state.cycle_page(if mods.shift() { -1 } else { 1 })
            }
            Key::Named(NamedKey::ArrowDown) => state.scroll_by(line),
            Key::Named(NamedKey::ArrowUp) => state.scroll_by(-line),
            Key::Named(NamedKey::PageDown) => state.scroll_by(page),
            Key::Named(NamedKey::PageUp) => state.scroll_by(-page),
            Key::Named(NamedKey::Home) => state.scroll_by(-state.max_scroll),
            Key::Named(NamedKey::End) => state.scroll_by(state.max_scroll),
            _ => false,
        };
        if changed {
            self.sync_settings_page();
            self.schedule_redraw();
        }
    }

    /// Clicks while the settings screen is open; none reaches the terminal.
    fn settings_mouse(
        &mut self,
        pressed: bool,
        button: MouseButton,
        pos: [f32; 2],
        event_loop: &ActiveEventLoop,
    ) {
        if pressed && self.settings_menu_press(pos, button == MouseButton::Left) {
            return;
        }
        if button == MouseButton::Right {
            if pressed {
                self.settings_text_menu(pos);
            }
            return;
        }
        if button != MouseButton::Left {
            return;
        }
        let ctx = self.settings_page_context();
        let hit = self
            .ui_state
            .hit_test(pos[0], pos[1])
            .filter(|h| h.enabled)
            .map(|h| (h.id, h.rect));
        let Some(state) = &mut self.settings_ui else {
            return;
        };
        let outcome = if pressed {
            let shift = Mods::from_winit(&self.modifiers).shift();
            state.press_at(hit, pos[0], pos[1], shift, &ctx)
        } else {
            state.release()
        };
        self.run_settings_outcome(outcome, event_loop);
    }

    /// Data the settings pages show from the rest of the app.
    fn settings_page_context(&self) -> PageContext {
        // The gallery's list once `settings-worker` loaded it (user themes
        // included); the bundled names until then.
        let mut theme_names: Vec<String> =
            match self.settings_ui.as_ref().and_then(|s| s.themes.as_ref()) {
                Some(cards) => cards.iter().map(|c| c.theme.name.clone()).collect(),
                None => theme::BUNDLED
                    .iter()
                    .map(|(name, _)| (*name).to_owned())
                    .collect(),
            };
        let current = &self.settings.theme.name;
        if !theme_names.iter().any(|n| n.eq_ignore_ascii_case(current)) {
            theme_names.push(current.clone());
        }
        let (detected_profiles, profiles_ready) = {
            let guard = self
                .profiles
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match guard.as_ref() {
                Some(list) => (
                    list.iter()
                        .map(|p| crate::ui::settings::profiles::DetectedProfile {
                            name: p.name.clone(),
                            command: p.command.display().to_string(),
                            icon: p.icon.clone(),
                        })
                        .collect(),
                    true,
                ),
                None => (Vec::new(), false),
            }
        };
        PageContext {
            theme_names,
            profile_names: self
                .visible_profiles()
                .into_iter()
                .map(|p| p.name)
                .collect(),
            history_paused: self.suggest.history().is_paused(),
            detected_profiles,
            profiles_ready,
            default_command: self.default_profile().command.display().to_string(),
            themes_dir: self.themes_dir.clone(),
            editors: self.editors.clone().unwrap_or_default(),
            editors_scanning: self.editors_scanning,
        }
    }

    fn send_settings_job(&mut self, job: SettingsJob) {
        match &self.settings_worker {
            Some(worker) => worker.send(job),
            None => self.push_toast(
                ToastKind::Error,
                "No config directory: this is not available".to_owned(),
            ),
        }
    }

    /// Opens a native file dialog for `kind`. Created here, on the main
    /// thread (macOS requires it), and awaited by `settings-worker`; on
    /// Linux the worker creates it through the xdg portal (or falls back).
    fn open_file_dialog(&mut self, kind: crate::ui::settings::transfer::DialogKind) {
        #[cfg(target_os = "linux")]
        {
            self.send_settings_job(SettingsJob::OpenDialog(kind));
        }
        #[cfg(not(target_os = "linux"))]
        {
            let future =
                crate::ui::settings::transfer::dialog_future(&kind, self.window.as_deref());
            self.send_settings_job(SettingsJob::AwaitDialog(kind, future));
        }
    }

    /// Exports user snippets (`code_editor.snippets.by_language`) to a JSON file off the UI thread.
    fn export_snippets_dialog(&mut self) {
        let by_lang = self
            .settings
            .config
            .code_editor
            .snippets
            .by_language
            .clone();
        let proxy = self.proxy.clone();
        let _ = std::thread::Builder::new()
            .name("snippets-export".to_owned())
            .spawn(move || {
                let Some(path) = rfd::FileDialog::new()
                    .set_file_name("xlr8-snippets.json")
                    .add_filter("JSON", &["json"])
                    .save_file()
                else {
                    return;
                };
                match crate::files::snippets::export_snippets_json(&by_lang)
                    .and_then(|json| std::fs::write(&path, json).map_err(|e| e.to_string()))
                {
                    Ok(()) => {
                        let _ = proxy.send_event(UserEvent::SettingsJobDone {
                            message: format!("Snippets exported to {}", path.display()),
                            error: false,
                        });
                    }
                    Err(err) => {
                        let _ = proxy.send_event(UserEvent::SettingsJobDone {
                            message: format!("Could not export snippets: {err}"),
                            error: true,
                        });
                    }
                }
            });
    }

    /// Imports xlr8 or VS Code snippets JSON and merges them into `config.json` off the UI thread.
    fn import_snippets_dialog(&mut self, default_language: String) {
        let current = self
            .settings
            .config
            .code_editor
            .snippets
            .by_language
            .clone();
        let Some(paths) = crate::config::paths::Paths::detect() else {
            self.push_toast(
                ToastKind::Warning,
                "Cannot locate config directory to save imported snippets.".to_owned(),
            );
            return;
        };
        let proxy = self.proxy.clone();
        let _ = std::thread::Builder::new()
            .name("snippets-import".to_owned())
            .spawn(move || {
                let Some(path) = rfd::FileDialog::new()
                    .add_filter("JSON", &["json"])
                    .pick_file()
                else {
                    return;
                };
                let res = std::fs::read_to_string(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|raw| {
                        crate::ui::settings::worker::import_snippets(
                            &paths,
                            &raw,
                            &default_language,
                            current,
                        )
                    });
                match res {
                    Ok(count) => {
                        let _ = proxy.send_event(UserEvent::SettingsJobDone {
                            message: format!("Imported {count} snippet(s)"),
                            error: false,
                        });
                    }
                    Err(err) => {
                        let _ = proxy.send_event(UserEvent::SettingsJobDone {
                            message: format!("Could not import snippets: {err}"),
                            error: true,
                        });
                    }
                }
            });
    }

    /// Runs what the settings screen asked for.
    fn run_settings_outcome(&mut self, outcome: Outcome, event_loop: &ActiveEventLoop) {
        let mut rest = Outcome {
            redraw: outcome.redraw,
            actions: Vec::new(),
        };
        let mut blocked = false;
        for action in outcome.actions {
            match action {
                // A close held back by the unsaved-changes bar also holds
                // back what was to follow it (`Open statistics`).
                SettingsAction::Close => blocked |= !self.close_settings(),
                SettingsAction::Perform(_) if blocked => {}
                SettingsAction::Perform(action) => {
                    self.perform(action, event_loop);
                    self.schedule_redraw();
                }
                other => rest.actions.push(other),
            }
        }
        self.run_settings_side_effects(rest);
        self.sync_settings_page();
    }

    /// Runs every settings action that needs no event loop (`Perform` is
    /// ignored here).
    fn run_settings_side_effects(&mut self, outcome: Outcome) {
        if outcome.redraw {
            self.schedule_redraw();
        }
        for action in outcome.actions {
            match action {
                SettingsAction::PreviewTheme(theme) => {
                    if theme.name.eq_ignore_ascii_case(&self.settings.theme.name) {
                        self.settings.theme = *theme;
                        self.settings
                            .config
                            .appearance
                            .apply(&mut self.settings.theme);
                        self.refresh_code_colors();
                        if let Some(renderer) = &mut self.renderer {
                            renderer.set_theme(&self.settings.theme);
                        }
                        self.renderers_changed();
                        self.schedule_redraw();
                    }
                }
                SettingsAction::Patch(patch) => match &self.settings_worker {
                    Some(worker) => worker.send(SettingsJob::Patch(patch)),
                    None => self.push_toast(
                        ToastKind::Error,
                        "No config directory: settings cannot be saved".to_owned(),
                    ),
                },
                SettingsAction::Perform(action) => {
                    log::debug!("settings: {action:?} needs the event loop; ignored");
                }
                SettingsAction::Close => {
                    self.close_settings();
                }
                SettingsAction::SaveConfig(text) => {
                    self.send_settings_job(SettingsJob::SaveConfigText(text));
                }
                SettingsAction::Toast { message, error } => {
                    let kind = if error {
                        ToastKind::Error
                    } else {
                        ToastKind::Info
                    };
                    self.push_toast(kind, message);
                }
                SettingsAction::Copy(text) => self.clipboard.store(ClipboardKind::Clipboard, text),
                SettingsAction::Paste => {
                    self.clipboard
                        .load(ClipboardKind::Clipboard, PasteTarget::SettingsJson);
                }
                SettingsAction::PasteField => {
                    self.clipboard
                        .load(ClipboardKind::Clipboard, PasteTarget::SettingsField);
                }
                SettingsAction::ThemeFile(op) => {
                    let job = match op {
                        ThemeFileOp::Write { file, theme } => SettingsJob::WriteTheme {
                            file,
                            theme: *theme,
                        },
                        ThemeFileOp::Rename { from, theme } => SettingsJob::RenameTheme {
                            from,
                            theme: *theme,
                        },
                        ThemeFileOp::Delete(file) => SettingsJob::DeleteTheme(file),
                    };
                    match &self.settings_worker {
                        Some(worker) => worker.send(job),
                        None => self.push_toast(
                            ToastKind::Error,
                            "No config directory: themes cannot be saved".to_owned(),
                        ),
                    }
                }
                SettingsAction::Ssh(command) => self.ssh_command(command),
                #[cfg(feature = "sql")]
                SettingsAction::Sql(command) => self.sql_command(command),
                SettingsAction::Dialog(kind) => self.open_file_dialog(kind),
                SettingsAction::ExportSnippets => self.export_snippets_dialog(),
                SettingsAction::ImportSnippets { default_language } => {
                    self.import_snippets_dialog(default_language);
                }
                SettingsAction::RestoreDefaultSnippets => {
                    self.send_settings_job(SettingsJob::Patch(
                        crate::config::patch::ConfigPatch::Remove {
                            path: vec![
                                "code_editor".to_owned(),
                                "snippets".to_owned(),
                                "by_language".to_owned(),
                            ],
                        },
                    ));
                    self.push_toast(
                        ToastKind::Info,
                        "Restored default snippets (built-in HTML5 ! active).".to_owned(),
                    );
                }
                SettingsAction::InstallExtension(id) => {
                    self.run_extension_job(id, true);
                }
                SettingsAction::UninstallExtension(id) => {
                    self.run_extension_job(id, false);
                }
                SettingsAction::Remote(command) => self.remote_command(command),
                SettingsAction::RefreshExtensions => {
                    self.refresh_extensions_status();
                }
                SettingsAction::ImportBundle(path) => {
                    self.send_settings_job(SettingsJob::ImportBundle(path))
                }
                SettingsAction::OpenConfigFolder => {
                    self.send_settings_job(SettingsJob::OpenConfigFolder)
                }
                SettingsAction::OpenCodeThemesFolder => {
                    self.send_settings_job(SettingsJob::OpenCodeThemesFolder)
                }
                SettingsAction::ResetPanels => self.reset_panel_positions(),
                SettingsAction::RescanEditors => self.detect_editors(true),
                SettingsAction::NeedModels => {
                    self.ai_send(crate::ai::worker::AiJob::Models { force: false });
                }
                SettingsAction::SaveApiKey(text) => {
                    if let Some(key) = crate::ai::secret::ApiKey::new(&text) {
                        self.ai_send(crate::ai::worker::AiJob::SaveKey(key));
                    }
                }
                SettingsAction::RemoveApiKey => self.ai_send(crate::ai::worker::AiJob::DeleteKey),
                SettingsAction::TestAi(model) => {
                    self.ai_send(crate::ai::worker::AiJob::Test { model });
                }
                SettingsAction::NeedFonts => {
                    // The font database is already in memory; listing it
                    // happens once per run, when the picker first opens.
                    let fonts = self
                        .renderer
                        .as_mut()
                        .map(|r| r.fonts_mut().monospace_families());
                    if let (Some(state), Some(fonts)) = (&mut self.settings_ui, fonts) {
                        state.set_fonts(fonts);
                        self.schedule_redraw();
                    }
                }
            }
        }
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

    /// Runs after every `present`: records the first frame and drives
    /// `--bench typing`.
    fn after_present(&mut self, event_loop: &ActiveEventLoop) {
        self.usage_monitor.note_frame();
        // The browser's native view follows the panel drawn (SPEC 14).
        self.sync_webview();
        let now = Instant::now();
        if self.first_frame.is_none() {
            let first = bench::since_process_start();
            log::debug!("first frame after {:.1} ms", bench::ms(first));
            self.first_frame = Some(first);
            // Deferred background indexing & suggestions start right after the
            // first frame so they never delay startup (SPEC 20).
            self.command_index.start_indexing();
            self.start_update_check();
            // Only a chosen code theme costs a read at startup (SPEC 22).
            if !self
                .settings
                .config
                .code_editor
                .theme
                .eq_ignore_ascii_case(crate::config::code_theme::DEFAULT_CODE_THEME)
                && let Some(worker) = &self.settings_worker
            {
                worker.send(SettingsJob::LoadCodeThemes);
            }
            if self
                .bench
                .as_ref()
                .is_none_or(|b| b.kind == BenchKind::Perf)
            {
                let proxy = self.proxy.clone();
                let worker = SuggestWorker::spawn(move |event| {
                    let event = match event {
                        WorkerEvent::CacheUpdated(path) => UserEvent::SuggestCacheUpdated { path },
                        WorkerEvent::CommandChecked(_) => UserEvent::CommandPathChecked,
                        WorkerEvent::ProjectRoot { cwd, root } => {
                            UserEvent::ProjectRootResolved { cwd, root }
                        }
                    };
                    let _ = proxy.send_event(event);
                });
                self.command_index.connect_paths(&worker);
                self.suggest.set_worker(worker);
                if let Some(cwd) = self.tabs.active().and_then(|t| t.cwd.clone()) {
                    self.suggest.preload(&cwd);
                }
            }
            for restore in std::mem::take(&mut self.deferred_restore) {
                self.spawn_restored(restore);
            }
        }
        let frame = self.last_frame.map(|t| now.saturating_duration_since(t));
        self.bench_files_frame(frame);
        self.bench_perf_frame(now);
        let mode = self.active_input_mode();
        let Some(typing) = self.bench.as_mut().and_then(|r| r.typing.as_mut()) else {
            return;
        };
        match typing.phase {
            TypingPhase::CodeOpen | TypingPhase::Code | TypingPhase::CodeIdle => {
                self.bench_code_frame(now, frame);
            }
            TypingPhase::WaitEditor => {
                if mode == InputMode::Editor {
                    log::info!("bench: input editor up, measuring it");
                    typing.phase = TypingPhase::Editor;
                    typing.deadline = Some(now + TYPING_SETTLE);
                }
            }
            TypingPhase::Editor | TypingPhase::Classic => {
                let Some((at, true)) = typing.pending else {
                    return;
                };
                typing.pending = None;
                let latency = now.saturating_duration_since(at);
                let phase = typing.phase;
                if phase == TypingPhase::Editor {
                    typing.editor.push(latency);
                } else {
                    typing.classic.push(latency);
                }
                if typing.next < typing.keys.len() {
                    typing.deadline = Some(now + TYPING_KEY_GAP);
                } else if phase == TypingPhase::Editor {
                    log::info!("bench: editor done, measuring classic mode");
                    typing.phase = TypingPhase::Classic;
                    typing.next = 0;
                    typing.deadline = Some(now + TYPING_SETTLE);
                    if let Some(tab) = self.tabs.active_mut() {
                        tab.editor.clear();
                    }
                    self.schedule_redraw();
                } else {
                    self.bench_code_open(event_loop);
                }
            }
        }
    }

    /// `--bench typing`, from `about_to_wait`: once the deadline passes,
    /// gives up on the editor (no shell integration, or blocks off) or
    /// injects the next key into the input editor or the PTY. The key's
    /// arrival here is the start of the measured latency.
    fn bench_typing_tick(&mut self, now: Instant, event_loop: &ActiveEventLoop) {
        let Some(typing) = self.bench.as_mut().and_then(|r| r.typing.as_mut()) else {
            return;
        };
        if typing.deadline.is_none_or(|d| now < d) {
            return;
        }
        typing.deadline = None;
        if matches!(
            typing.phase,
            TypingPhase::CodeOpen | TypingPhase::Code | TypingPhase::CodeIdle
        ) {
            self.bench_code_tick(now, event_loop);
            return;
        }
        if typing.phase == TypingPhase::WaitEditor {
            log::warn!(
                "bench: no input editor after {} s (shell integration or blocks off), measuring classic mode only",
                TYPING_EDITOR_TIMEOUT.as_secs()
            );
            typing.phase = TypingPhase::Classic;
            typing.deadline = Some(now + TYPING_SETTLE);
            self.schedule_redraw();
            return;
        }
        if typing.pending.is_some() {
            return;
        }
        let at = Instant::now();
        let Some(&key) = typing.keys.get(typing.next) else {
            return;
        };
        typing.next += 1;
        let phase = typing.phase;
        typing.pending = Some((at, phase == TypingPhase::Editor));
        if phase == TypingPhase::Editor {
            if let Some(tab) = self.tabs.active_mut() {
                match key {
                    BenchKey::Char(c) => tab.editor.insert_str(c.encode_utf8(&mut [0; 4])),
                    BenchKey::Backspace => {
                        tab.editor.backspace();
                    }
                }
            }
            self.schedule_redraw();
        } else {
            let Some(session) = self.active_session() else {
                return;
            };
            match key {
                BenchKey::Char(c) => session.write(c.encode_utf8(&mut [0; 4]).as_bytes()),
                BenchKey::Backspace => session.write(b"\x7f"),
            }
            self.scroll_viewport(Scroll::Bottom);
        }
    }

    /// Ends `--bench`: writes the report, logs it and exits.
    fn finish_bench(&mut self, event_loop: &ActiveEventLoop) {
        let (Some(run), Some(renderer), Some(tab)) =
            (&self.bench, &self.renderer, self.tabs.active())
        else {
            return;
        };
        let seconds = run.started.map_or(0.0, |t| t.elapsed().as_secs_f64());
        let empty = FrameStats::default();
        let stats = renderer.stats().unwrap_or(&empty);
        let (adapter, backend) = renderer.adapter();
        let size = tab.session.size();
        let raster = renderer.raster_stats();
        let bytes = if run.file.is_some() { BENCH_BYTES } else { 0 };
        let report = BenchReport {
            kind: run.kind,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            os: std::env::consts::OS.to_owned(),
            adapter: adapter.to_owned(),
            backend,
            present_mode: format!("{:?}", renderer.present_mode()),
            grid: [size.cols, size.rows],
            bytes,
            seconds,
            mb_per_s: if seconds > 0.0 {
                bytes as f64 / 1e6 / seconds
            } else {
                0.0
            },
            frames: stats.len(),
            frame_mean_ms: bench::ms(stats.mean()),
            frame_p99_ms: bench::ms(stats.p99()),
            frame_max_ms: bench::ms(stats.max()),
            builtin_box_drawing: self.settings.config.font.builtin_box_drawing,
            raster_builtin_us: raster.builtin.mean_us(),
            raster_font_us: raster.font.mean_us(),
            first_frame_ms: self.first_frame.map_or(0.0, bench::ms),
            key_to_present_editor_ms_mean: run
                .typing
                .as_ref()
                .map_or(0.0, |t| bench::ms(t.editor.mean())),
            key_to_present_editor_ms_p99: run
                .typing
                .as_ref()
                .map_or(0.0, |t| bench::ms(t.editor.p99())),
            key_to_present_classic_ms_mean: run
                .typing
                .as_ref()
                .map_or(0.0, |t| bench::ms(t.classic.mean())),
            key_to_present_classic_ms_p99: run
                .typing
                .as_ref()
                .map_or(0.0, |t| bench::ms(t.classic.p99())),
            code: run.typing.as_ref().and_then(|t| t.code.report()),
            diff: run.typing.as_ref().and_then(|t| t.code.diff_report()),
            files: run
                .files
                .as_ref()
                .map(bench_files::FilesRun::finished_report),
            session: run
                .session
                .as_ref()
                .zip(run.file.as_deref())
                .map(|(_, file)| {
                    let mut session = crate::bench_session::SessionBenchReport {
                        restore_first_frame_ms: self.first_frame.map_or(0.0, bench::ms),
                        ui_frame_p99_during_save_ms: bench::ms(stats.p99()),
                        ..Default::default()
                    };
                    log::info!("bench: snapshots and scanner throughput (no window)…");
                    crate::bench_session::measure(file, &mut session);
                    session
                }),
            perf: run.perf.as_ref().map(bench_perf::PerfRun::finished_report),
            api: run.api.as_ref().map(|a| a.report.clone()),
            project: run.project.as_ref().map(|p| p.report.clone()),
            workspace: run.workspace.as_ref().map(|p| p.report.clone()),
            #[cfg(feature = "sql")]
            sql: run.sql.as_ref().map(|p| p.report.clone()),
            ssh: run.ssh.as_ref().map(|s| s.report.clone()),
            remote: run.remote.as_ref().map(|r| r.report.clone()),
        };
        match report.write() {
            Ok(path) => log::info!("bench report written to {}", path.display()),
            Err(err) => log::error!("failed to write bench report: {err}"),
        }
        match serde_json::to_string(&report) {
            Ok(json) => log::info!("bench: {json}"),
            Err(err) => log::error!("failed to serialize bench report: {err}"),
        }
        for tab in self.tabs.tabs_mut() {
            tab.session.kill();
        }
        event_loop.exit();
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

    /// Applies settings read by the config watcher, part by part. Unchanged
    /// settings cost nothing: no work and no frame.
    /// Returns whether anything changed.
    fn apply_settings(&mut self, settings: Settings, changed_at: Instant) -> bool {
        let diff = SettingsDiff::new(&self.settings, &settings);
        if !diff.any() {
            log::debug!("config: no effective change");
            return false;
        }
        let old_history = self.settings.config.history.clone();
        let old_decorations = self.settings.config.window.decorations;
        let old_files = self.settings.config.files;
        let old_keybindings = self.settings.config.keybindings.clone();
        self.settings = settings;
        apply_ui_globals(&self.settings.config);
        self.refresh_code_colors();
        if self.settings.config.keybindings != old_keybindings {
            self.nav_tooltips = NavTooltips::build(&self.settings.keymap);
        }
        self.sync_port_detection();
        // `browser.embedded: false` closes the built-in browser (SPEC 14).
        if !self.settings.config.browser.embedded && self.browser.open {
            self.close_browser_panel();
        }
        if !self.settings.config.notifications.enabled {
            // `notifications.enabled: false` turns the badges off too.
            for tab in self.tabs.tabs_mut() {
                tab.attention = false;
            }
        }
        if self.settings.config.files != old_files {
            self.sync_files_root(true);
        }
        if self.settings.config.window.decorations != old_decorations {
            self.apply_decorations();
        }
        self.ui_state
            .anims
            .set_mode(self.settings.config.ui.animations);
        self.toasts.set_mode(self.settings.config.ui.animations);
        self.usage_monitor
            .set_enabled(self.settings.config.ui.show_app_usage, &self.proxy);
        if !self.settings.config.ui.show_app_usage && self.app_usage.take().is_some() {
            self.schedule_redraw();
        }
        self.apply_history_config(&old_history);
        let active_mode = self.active_input_mode();
        let active_editor_lines = self.tabs.active().map_or(1, |t| t.editor.line_count());
        let dock_now = self.renderer.as_ref().map(|r| {
            let eff = self.settings.config.ui_scale
                * zoom_factor(self.settings.config.font.size, self.font_zoom)
                * r.scale();
            self.dock_px(r.surface_size()[0], eff, Instant::now())
        });
        if diff.font || diff.theme || diff.shape {
            self.renderers_changed();
        }
        let config = &self.settings.config;
        let mut resized = false;
        if let Some(renderer) = &mut self.renderer {
            if diff.font {
                let params = content_font(config, self.font_zoom);
                resized |= renderer.set_font(&params, config.padding);
                self.text_cache.clear();
            }
            if diff.ui_scale {
                let [w, h] = renderer.surface_size();
                let eff = config.ui_scale
                    * zoom_factor(config.font.size, self.font_zoom)
                    * renderer.scale();
                let sb_w = dock_now.unwrap_or_default();
                let ed_h = match active_mode {
                    InputMode::Editor => compute_editor_height_px(
                        active_editor_lines,
                        config.editor.max_height_lines,
                        renderer.cell().height,
                        eff,
                        false,
                    ),
                    InputMode::DirectCommand => {
                        compute_editor_height_px(1, 1, renderer.cell().height, eff, true)
                    }
                    InputMode::DirectTui | InputMode::Classic => 0.0,
                };
                let insets = Self::chrome_insets(
                    config.ui_scale * zoom_factor(config.font.size, self.font_zoom),
                    renderer.scale(),
                    w,
                    h,
                    sb_w,
                    ed_h,
                    self.dock_right_logical,
                    self.solo.is_none(),
                );
                resized |= renderer.set_insets(insets);
                self.text_cache.clear();
            }
            if diff.theme {
                renderer.set_theme(&self.settings.theme);
            }
        }
        if diff.term {
            for tab in self.tabs.tabs_mut() {
                tab.session.set_options(config);
            }
            if let Some(renderer) = &mut self.renderer {
                renderer.damage_all();
            }
        }
        #[cfg(target_os = "macos")]
        if diff.option_as_meta
            && let Some(window) = &self.window
        {
            use winit::platform::macos::WindowExtMacOS;
            window.set_option_as_alt(option_as_alt(config.behavior.option_as_meta));
        }
        if diff.layout {
            self.layout_mode = self.settings.config.layout.mode;
            self.dock.set_open(
                SidebarSection::Sessions,
                self.settings.config.layout.sidebar_open,
            );
            self.dock.set_width(
                SidebarSection::Sessions,
                self.settings.config.layout.sidebar_width,
            );
            self.dock.set_width(
                SidebarSection::Files,
                self.settings.config.layout.tools_width,
            );
            if self.layout_mode == LayoutMode::Tabs
                && self.sidebar.section == SidebarSection::Sessions
            {
                self.sidebar.section = SidebarSection::Files;
            }
            self.sync_watch();
            self.sync_layout_anims();
        }
        if diff.transparency {
            self.sync_transparency();
        }
        if diff.shape {
            // Every measured text and every bar height may have changed.
            self.text_cache.clear();
            self.relayout();
        }
        // Keymap and behavior flags are read from `self.settings` directly.
        if resized && let Some(size) = self.window.as_ref().map(|window| window.inner_size()) {
            self.resize_session(size);
        }
        log::debug!(
            "config: applied {:?} after the file event",
            changed_at.elapsed()
        );
        if diff.visible() {
            self.schedule_redraw();
        }
        true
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

    /// Records finished commands in the history and statistics and mirrors
    /// them to the store.
    fn record_finished(&mut self, cmds: Vec<FinishedCommand>) {
        if cmds.is_empty() || !self.recording_history() {
            return;
        }
        for cmd in cmds {
            self.suggest.history_mut().record(&cmd);
            self.stats.record(&cmd);
            if !self.history_loaded {
                self.preload_records.push(cmd.clone());
            }
            if let Some(store) = &self.history_store {
                store.send(StoreEvent::Record(cmd));
            }
        }
        self.reset_history_search();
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

    /// Keyboard input: shortcuts first, then routed to the built-in input
    /// editor in [`InputMode::Editor`] or directly to the PTY otherwise.
    fn handle_key(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) {
        Self::run_stages(KEY_ORDER, |stage| stage(self, event, event_loop));
    }

    /// Closing (SPEC 14): nothing goes to the shells any more.
    fn key_closing(&mut self, _: &KeyEvent, _: &ActiveEventLoop) -> bool {
        !self.shutdown.is_running()
    }

    /// A question on screen takes every key.
    fn key_question(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) -> bool {
        if matches!(self.prompt, Prompt::CloseConfirm(_)) {
            self.close_dialog_key(event, event_loop);
            return true;
        }
        if matches!(self.prompt, Prompt::ScmConfirm(_)) {
            self.scm_confirm_key(event);
            return true;
        }
        if matches!(self.prompt, Prompt::KillConfirm(_)) {
            // `Enter` and `Esc` press the first button: Cancel.
            if event.state == ElementState::Pressed
                && matches!(
                    event.logical_key,
                    Key::Named(NamedKey::Enter | NamedKey::Escape)
                )
            {
                self.kill_confirm_button(0);
            }
            return true;
        }
        if matches!(self.prompt, Prompt::RemoteConfirm(_)) {
            // `Enter` and `Esc` press the first button: Deny, or Close.
            if event.state == ElementState::Pressed
                && matches!(
                    event.logical_key,
                    Key::Named(NamedKey::Enter | NamedKey::Escape)
                )
            {
                self.remote_confirm_button(0, event_loop);
            }
            return true;
        }
        if matches!(self.prompt, Prompt::FilesConfirm(_)) {
            self.files_confirm_key(event);
            return true;
        }
        #[cfg(feature = "sql")]
        if matches!(self.prompt, Prompt::SqlConfirm(_)) {
            self.sql_confirm_key(event);
            return true;
        }
        if matches!(self.prompt, Prompt::ApiConfirm(_)) {
            self.api_confirm_key(event);
            return true;
        }
        if matches!(self.prompt, Prompt::EditorConfirm(_)) {
            self.editor_confirm_key(event);
            return true;
        }
        false
    }

    /// `Esc` drops what is being dragged in Files.
    fn key_files_drag(&mut self, event: &KeyEvent, _: &ActiveEventLoop) -> bool {
        if event.state == ElementState::Pressed
            && event.logical_key == Key::Named(NamedKey::Escape)
            && self.sidebar.files.drag.as_ref().is_some_and(|d| d.active)
        {
            self.sidebar.files.drag = None;
            self.schedule_redraw();
            return true;
        }
        false
    }

    /// The application menu.
    fn key_app_menu(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) -> bool {
        if let Some(renderer) = &mut self.renderer {
            renderer.note_activity(Instant::now());
        }
        if self.app_menu.is_some() {
            self.app_menu_key(event, event_loop);
            return true;
        }
        false
    }

    /// The panels' shortcuts, and a rename in Files.
    fn key_panels(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) -> bool {
        self.panel_shortcut(event, event_loop) || self.files_rename_key(event)
    }

    /// The settings screen.
    fn key_settings(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) -> bool {
        if self.settings_ui.is_some() {
            self.settings_key(event, event_loop);
            return true;
        }
        false
    }

    /// The field or menu that has the keyboard.
    fn key_prompt(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) -> bool {
        if !matches!(self.prompt, Prompt::None) {
            self.prompt_key(event, event_loop);
            return true;
        }
        false
    }

    /// The tools panel's own window (v0.19.0).
    fn key_tools_window(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) -> bool {
        // The tools panel's own window (v0.19.0): only shortcuts; no key
        // reaches the main window's terminal from there.
        if self.solo_tools() {
            let mods = Mods::from_winit(&self.modifiers);
            if event.state == ElementState::Pressed
                && let Some(action) = self
                    .settings
                    .keymap
                    .lookup(&event.key_without_modifiers(), mods)
            {
                self.perform(action, event_loop);
            }
            return true;
        }
        false
    }

    /// `quick_open` wins everywhere (SPEC 32).
    fn key_quick_open(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) -> bool {
        // `quick_open` wins everywhere, also over the viewer's keys
        // (SPEC 32).
        let bound = self.bound_action(event);
        if bound == Some(Action::QuickOpen) {
            if event.state == ElementState::Pressed {
                self.perform(Action::QuickOpen, event_loop);
            }
            return true;
        }
        false
    }

    /// What has the focus: a file, the input editor or the program.
    fn key_focused(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) -> bool {
        // The file viewer's own keys come before the keymap; the rest of
        // its keys never reach the terminal.
        let viewer = self.viewer_active();
        if viewer && self.viewer_key(event) {
            return true;
        }
        let mode = self.sync_active_input_mode();
        let mods = Mods::from_winit(&self.modifiers);
        if let Some(action) = self.bound_action(event) {
            let consumed = if event.state == ElementState::Released {
                // A shortcut's release is swallowed with it, unless the
                // press went to the PTY.
                action != Action::CopyOrInterrupt
                    && !(action == Action::ApiSend && self.api_active().is_none())
                    && !(action == Action::HistorySearch && mode != InputMode::Editor)
            } else {
                self.perform(action, event_loop)
            };
            if consumed {
                return true;
            }
        }
        // The app has the focus (a press between the windows): keys go to
        // no terminal.
        if viewer || self.keyboard_to_app() {
            return true;
        }
        // Nothing runs behind a disconnected SSH tab: `Enter` reconnects
        // (SPEC 36).
        if let Some(id) = self
            .tabs
            .active()
            .filter(|t| ssh_ui::is_down(&t.session))
            .map(|t| t.id)
        {
            if event.state == ElementState::Pressed
                && event.logical_key == Key::Named(NamedKey::Enter)
            {
                self.ssh_reconnect(id, false);
            }
            return true;
        }
        if mode == InputMode::Editor {
            if event.state == ElementState::Pressed {
                self.handle_editor_key(event, mods);
            }
            return true;
        }
        let Some(tab) = self.tabs.active() else {
            return true;
        };
        let session = &tab.session;
        // `Esc` ends a selection made with the keys; the program does not get
        // it.
        if event.state == ElementState::Pressed
            && event.logical_key == Key::Named(NamedKey::Escape)
            && self.key_selection.take().is_some_and(|s| s.tab == tab.id)
            && session.term().lock().selection.take().is_some()
        {
            self.schedule_redraw();
            return true;
        }
        let Some(mut bytes) = key_to_bytes(event, &self.modifiers, &session.keyboard_mode()) else {
            return true;
        };
        // At an integrated prompt (classic view), the first key after a
        // resize gets the same guard as an editor command.
        if event.state == ElementState::Pressed && !is_modifier_key(&event.logical_key) {
            let at_prompt = {
                let log = session
                    .command_log()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                log.is_integrated() && log.current().is_none()
            };
            if at_prompt {
                guard_after_resize(&mut bytes, tab.profile.kind(), session.take_resized());
            }
        }
        session.write(&bytes);
        // A real key press (not a release, not a bare modifier sent in
        // win32/kitty mode) returns to the bottom and clears the selection,
        // so Ctrl+C on a forgotten selection interrupts instead of copying.
        if event.state == ElementState::Pressed && !is_modifier_key(&event.logical_key) {
            self.key_selection = None;
            if session.term().lock().selection.take().is_some() {
                self.schedule_redraw();
            }
            self.scroll_viewport(Scroll::Bottom);
        }
        false
    }

    /// The shortcuts that open and close the side panels work wherever the
    /// keyboard is (v1.10.0): a search field, the commit message, the settings,
    /// a file. Returns whether the key was one of them.
    fn panel_shortcut(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) -> bool {
        // A dialog, or a shortcut being recorded, takes every key.
        let busy = match &self.prompt {
            Prompt::PasteConfirm(_)
            | Prompt::Palette(_)
            | Prompt::HistorySearch(_)
            | Prompt::Welcome(_)
            | Prompt::BranchPicker(_)
            | Prompt::ApiDialog(_) => true,
            #[cfg(feature = "sql")]
            Prompt::SqlPassword(_) => true,
            _ => self
                .settings_ui
                .as_ref()
                .is_some_and(|s| s.capture.is_some()),
        };
        if busy {
            return false;
        }
        let mods = Mods::from_winit(&self.modifiers);
        let Some(action) = self
            .settings
            .keymap
            .lookup(&event.key_without_modifiers(), mods)
            .filter(|action| action.is_panel())
        else {
            return false;
        };
        if action == Action::ToggleSidebar && self.program_keeps_ctrl_b() {
            return false;
        }
        // Held down, it toggles once.
        if event.state == ElementState::Pressed && !event.repeat {
            self.perform(action, event_loop);
        }
        true
    }

    /// Whether the focused terminal runs a program whose own commands start
    /// with `Ctrl+B`: tmux and the pagers and editors of the vi family. Any
    /// other full-screen program leaves it to the Sessions panel.
    fn program_keeps_ctrl_b(&self) -> bool {
        if self.settings_ui.is_some() || !matches!(self.prompt, Prompt::None) {
            return false;
        }
        let Some(tab) = self.tabs.active().filter(|t| !t.is_viewer()) else {
            return false;
        };
        if !tab.session.mode().contains(TermMode::ALT_SCREEN) {
            return false;
        }
        tab.running_command.as_deref().is_some_and(uses_ctrl_b)
    }

    /// Routes a key press to the active tab's [`InputEditor`] in
    /// `InputMode::Editor`. With the completion popup open, its keys come
    /// first and any other edit refilters it.
    fn handle_editor_key(&mut self, event: &KeyEvent, mods: Mods) {
        if self.completion.is_some() && self.completion_key(event, mods) {
            return;
        }
        self.handle_editor_key_inner(event, mods);
        if self.completion.is_some() {
            self.refresh_completion();
        }
    }

    /// Keys of the open completion popup: `Tab`/`↓` next, `Shift+Tab`/`↑`
    /// previous, `Enter` accepts without running, `Esc` closes. Returns
    /// whether the key was used.
    fn completion_key(&mut self, event: &KeyEvent, mods: Mods) -> bool {
        let Some(popup) = &mut self.completion else {
            return false;
        };
        match &event.logical_key {
            Key::Named(NamedKey::Tab) if mods.shift() => popup.prev(),
            Key::Named(NamedKey::Tab) | Key::Named(NamedKey::ArrowDown) => popup.next(),
            Key::Named(NamedKey::ArrowUp) => popup.prev(),
            Key::Named(NamedKey::Enter) => {
                let item = popup.selected_item().cloned();
                self.completion = None;
                if let Some(item) = item {
                    self.apply_completion(&item);
                }
            }
            Key::Named(NamedKey::Escape) => self.completion = None,
            _ => return false,
        }
        self.schedule_redraw();
        true
    }

    /// Snapshot of `tab`'s editor for the suggestion engine.
    fn editor_snapshot(tab: &Tab) -> EditorSnapshot {
        tab.editor.snapshot(
            tab.cwd.clone(),
            tab.project_root.clone(),
            tab.profile.kind(),
        )
    }

    /// `Tab` in the editor, zsh style: one candidate is inserted; several
    /// insert their common prefix (when it lengthens the token) and open the
    /// popup; if the cache missed and a background listing was requested,
    /// remembers a [`PendingTab`] so `UserEvent::SuggestCacheUpdated` finishes
    /// the completion automatically without a second `Tab` press.
    fn tab_complete(&mut self) {
        let Some(tab) = self.tabs.active() else {
            return;
        };
        let tab_id = tab.id;
        let mut snapshot = Self::editor_snapshot(tab);
        let (mut items, requested_missing) = self.suggest.completions_status(&snapshot);
        if items.is_empty() && requested_missing {
            self.pending_tab = Some(PendingTab {
                tab_id,
                text: snapshot.text,
                cursor_byte: snapshot.cursor_byte,
                requested_at: Instant::now(),
            });
            return;
        }
        self.pending_tab = None;
        if items.len() > 1
            && let Some((range, prefix)) = common_insertion(&items)
            && let Some(current) = snapshot.text.get(range.clone())
            && prefix.len() > current.len()
        {
            if let Some(tab) = self.tabs.active_mut() {
                tab.editor.replace_range(range, &prefix);
                snapshot = Self::editor_snapshot(tab);
            }
            items = self.suggest.completions_status(&snapshot).0;
        }
        match items.len() {
            0 => {}
            1 => self.apply_completion(&items[0]),
            _ => {
                let token_start = analyze_token(&snapshot.text, snapshot.cursor_byte)
                    .map_or(snapshot.cursor_byte, |c| c.replace.start);
                self.completion = Some(CompletionPopup::new(tab_id, items, token_start));
            }
        }
        self.schedule_redraw();
    }

    /// Resolves a [`PendingTab`] when `UserEvent::SuggestCacheUpdated` arrives,
    /// discarding it if the editor, cursor, active tab or timeout changed.
    fn resolve_pending_tab(&mut self) {
        let Some(pending) = self.pending_tab.take() else {
            return;
        };
        if pending.requested_at.elapsed() > PENDING_TAB_TIMEOUT {
            return;
        }
        let matches = self.tabs.active().is_some_and(|tab| {
            tab.id == pending.tab_id
                && tab.editor.text() == pending.text
                && tab.editor.cursor() == pending.cursor_byte
        });
        if !matches {
            return;
        }
        self.tab_complete();
    }

    /// Replaces the candidate's range of the active editor with its text.
    fn apply_completion(&mut self, item: &CompletionItem) {
        if let Some(tab) = self.tabs.active_mut() {
            tab.editor
                .replace_range(item.replace.clone(), &item.insert_text);
            self.schedule_redraw();
        }
    }

    /// Recomputes the open popup's candidates for the current text: closes
    /// it when the cursor went before the token, the tab changed or nothing
    /// matches any more.
    fn refresh_completion(&mut self) {
        let Some(popup) = &self.completion else {
            return;
        };
        let items = match self.tabs.active() {
            Some(tab)
                if tab.id == popup.tab
                    && tab.input_mode == InputMode::Editor
                    && tab.editor.cursor() >= popup.token_start =>
            {
                self.suggest.completions(&Self::editor_snapshot(tab))
            }
            _ => Vec::new(),
        };
        if items.is_empty() {
            self.completion = None;
        } else if let Some(popup) = &mut self.completion {
            popup.set_items(items);
        }
        self.schedule_redraw();
    }

    fn handle_editor_key_inner(&mut self, event: &KeyEvent, mods: Mods) {
        if !matches!(event.logical_key, Key::Named(NamedKey::Tab)) {
            self.pending_tab = None;
        }
        let is_mac = cfg!(target_os = "macos");
        let cmd_mod = if is_mac {
            mods.super_key() && !mods.ctrl() && !mods.alt()
        } else {
            mods.ctrl() && !mods.alt() && !mods.super_key()
        };
        let word_mod = if is_mac {
            mods.alt() && !mods.ctrl() && !mods.super_key()
        } else {
            mods.ctrl() && !mods.alt() && !mods.super_key()
        };
        let base = event.key_without_modifiers();

        // Standard editor shortcuts (Ctrl+A/X/V/Z/Y on Win/Linux, Cmd+A/X/V/Z on macOS).
        if cmd_mod && let Key::Character(c) = &base {
            match c.to_ascii_lowercase().as_str() {
                "a" => {
                    if let Some(tab) = self.tabs.active_mut() {
                        tab.editor.select_all();
                        self.schedule_redraw();
                    }
                    return;
                }
                "x" => {
                    if let Some(text) = self.tabs.active_mut().and_then(|t| t.editor.cut()) {
                        self.clipboard.store(ClipboardKind::Clipboard, text);
                        self.schedule_redraw();
                    }
                    return;
                }
                "v" => {
                    self.clipboard
                        .load(ClipboardKind::Clipboard, PasteTarget::InputEditor);
                    return;
                }
                "z" => {
                    if let Some(tab) = self.tabs.active_mut() {
                        let changed = if mods.shift() {
                            tab.editor.redo()
                        } else {
                            tab.editor.undo()
                        };
                        if changed {
                            self.schedule_redraw();
                        }
                    }
                    return;
                }
                "y" if !is_mac => {
                    if let Some(tab) = self.tabs.active_mut()
                        && tab.editor.redo()
                    {
                        self.schedule_redraw();
                    }
                    return;
                }
                _ => {}
            }
        }

        let submit_on_enter = self.settings.config.editor.submit_on_enter;
        let auto_close_quotes = self.settings.config.editor.auto_close_quotes;
        let quotes = |tab: &Tab| QuoteOptions {
            enabled: auto_close_quotes,
            shell: tab.profile.kind(),
        };
        match &event.logical_key {
            Key::Named(NamedKey::Enter) => {
                if should_submit(submit_on_enter, mods.shift()) {
                    self.submit_editor_command();
                } else if let Some(tab) = self.tabs.active_mut() {
                    tab.editor.insert_newline();
                    self.schedule_redraw();
                }
            }
            Key::Named(NamedKey::Backspace) => {
                if let Some(tab) = self.tabs.active_mut() {
                    let changed = match Reach::of(mods) {
                        Reach::Char => tab.editor.backspace_with(quotes(tab)),
                        reach => tab.editor.erase_back(reach),
                    };
                    if changed {
                        self.schedule_redraw();
                    }
                }
            }
            Key::Named(NamedKey::Delete) => {
                if let Some(tab) = self.tabs.active_mut() {
                    let changed = match Reach::of(mods) {
                        Reach::Char => tab.editor.delete_forward_with(quotes(tab)),
                        reach => tab.editor.erase_forward(reach),
                    };
                    if changed {
                        self.schedule_redraw();
                    }
                }
            }
            Key::Named(NamedKey::ArrowLeft) => {
                if let Some(tab) = self.tabs.active_mut() {
                    tab.editor.go_left(Reach::of_arrow(mods), mods.shift());
                    self.schedule_redraw();
                }
            }
            Key::Named(NamedKey::ArrowRight) => {
                // With ghost text visible, `→` accepts it all and
                // `Ctrl+→` (`Option+→` on macOS) its next word.
                if !mods.shift()
                    && let Some(ghost) = self.active_ghost()
                {
                    let accept = if word_mod {
                        ghost_next_word(&ghost)
                    } else {
                        &ghost
                    };
                    if let Some(tab) = self.tabs.active_mut() {
                        tab.editor.accept_ghost(accept, &ghost);
                        self.schedule_redraw();
                    }
                    return;
                }
                if let Some(tab) = self.tabs.active_mut() {
                    tab.editor.go_right(Reach::of_arrow(mods), mods.shift());
                    self.schedule_redraw();
                }
            }
            Key::Named(NamedKey::ArrowUp) => {
                if let Some(tab) = self.tabs.active_mut() {
                    // Built once per walk: session commands, then the
                    // persistent history by most recent use.
                    if !tab.editor.is_navigating_history() {
                        let session = {
                            let log = tab
                                .session
                                .command_log()
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            session_history(
                                log.records().iter().filter_map(|r| r.command.as_deref()),
                            )
                        };
                        tab.history_nav =
                            navigation_history(&session, self.suggest.history().by_recency());
                    }
                    let history = std::mem::take(&mut tab.history_nav);
                    let moved = tab.editor.move_up_or_history(mods.shift(), &history);
                    tab.history_nav = history;
                    if moved {
                        self.schedule_redraw();
                    }
                }
            }
            Key::Named(NamedKey::ArrowDown) => {
                if let Some(tab) = self.tabs.active_mut() {
                    // Built once per walk: session commands, then the
                    // persistent history by most recent use.
                    if !tab.editor.is_navigating_history() {
                        let session = {
                            let log = tab
                                .session
                                .command_log()
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            session_history(
                                log.records().iter().filter_map(|r| r.command.as_deref()),
                            )
                        };
                        tab.history_nav =
                            navigation_history(&session, self.suggest.history().by_recency());
                    }
                    let history = std::mem::take(&mut tab.history_nav);
                    let moved = tab.editor.move_down_or_history(mods.shift(), &history);
                    tab.history_nav = history;
                    if moved {
                        self.schedule_redraw();
                    }
                }
            }
            Key::Named(NamedKey::Home) => {
                if let Some(tab) = self.tabs.active_mut() {
                    tab.editor.move_home(mods.shift());
                    self.schedule_redraw();
                }
            }
            Key::Named(NamedKey::End) => {
                if !mods.shift()
                    && !word_mod
                    && let Some(ghost) = self.active_ghost()
                {
                    if let Some(tab) = self.tabs.active_mut() {
                        tab.editor.accept_ghost(&ghost, &ghost);
                        self.schedule_redraw();
                    }
                    return;
                }
                if let Some(tab) = self.tabs.active_mut() {
                    tab.editor.move_end(mods.shift());
                    self.schedule_redraw();
                }
            }
            Key::Named(NamedKey::Escape) => {
                if let Some(tab) = self.tabs.active_mut() {
                    if tab.editor.has_selection() {
                        tab.editor.clear_selection();
                        self.schedule_redraw();
                    } else if tab.blocks.selected.take().is_some() {
                        self.schedule_redraw();
                    }
                }
            }
            Key::Named(NamedKey::Tab) if !mods.shift() => self.tab_complete(),
            _ => {
                // Printable text (allow AltGr on Windows/Linux, ignore Ctrl+key / Cmd+key).
                let text = event
                    .text
                    .as_deref()
                    .filter(|t| !t.is_empty() && !t.chars().any(char::is_control));
                if let Some(text) = text
                    && (!mods.ctrl() || mods.alt())
                    && !mods.super_key()
                    && let Some(tab) = self.tabs.active_mut()
                {
                    tab.editor.type_text(text, quotes(tab));
                    if text.contains('/') || text.contains('\\') || text.contains(' ') {
                        let snapshot = Self::editor_snapshot(tab);
                        self.suggest.prefetch_path(&snapshot);
                    }
                    self.schedule_redraw();
                }
            }
        }
    }

    /// Submits the current editor text to the active tab's PTY, clears the
    /// editor, and scrolls the block viewport to the bottom.
    fn submit_editor_command(&mut self) {
        let vh = self.block_viewport_rect().h;
        self.completion = None;
        self.pending_tab = None;
        let Some(tab) = self.tabs.active_mut() else {
            return;
        };
        let text = tab.editor.text().to_owned();
        // A leading space keeps the command out of the history even when the
        // shell strips it from `OSC 633;E` (`HISTCONTROL=ignorespace`).
        if text.starts_with([' ', '\t']) {
            let next = tab
                .session
                .command_log()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .next_id();
            tab.private_cmd_id = Some(next);
        }
        let bracketed = tab.session.mode().contains(TermMode::BRACKETED_PASTE);
        let shell = tab.profile.kind();
        let mut bytes = format_for_pty(&text, bracketed, shell);
        guard_after_resize(&mut bytes, shell, tab.session.take_resized());
        tab.session.write(&bytes);
        tab.editor.clear();
        tab.blocks.scroll_to_bottom(vh);
        self.schedule_redraw();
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

    /// Scrolls the viewport; if it moved, redraws (the scrollbar shows on
    /// its own when the offset changes).
    fn scroll_viewport(&mut self, scroll: Scroll) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        let key = AnimKey::SmoothScroll(tab.id.0);
        let moved = tab.session.scroll(scroll);
        // A direct scroll ends a smooth one where it is.
        self.ui_state.anims.remove(key);
        if moved {
            self.schedule_redraw();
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

    /// Zooms the terminal font by `delta` points for this session (not
    /// saved; `Ctrl+0` resets it).
    fn zoom(&mut self, delta: f32) {
        let base = self.settings.config.font.size;
        let (min, max) = crate::config::FONT_SIZE_RANGE;
        let zoom = (self.font_zoom + delta).clamp(min - base, max - base);
        if (zoom - self.font_zoom).abs() < f32::EPSILON {
            return;
        }
        self.font_zoom = zoom;
        self.renderers_changed();
        let params = self.font_params();
        let padding = self.settings.config.padding;
        let resized = self
            .renderer
            .as_mut()
            .is_some_and(|r| r.set_font(&params, padding));
        self.text_cache.clear();
        if resized && let Some(size) = self.window.as_ref().map(|w| w.inner_size()) {
            self.resize_session(size);
        }
        self.schedule_redraw();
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

    /// Smooth scroll key of the active tab (grid or blocks).
    fn smooth_key(&self) -> Option<AnimKey> {
        self.tabs.active().map(|t| AnimKey::SmoothScroll(t.id.0))
    }

    /// Smoothly scrolls the grid by `lines` (positive: into the history),
    /// retargeting a scroll in progress (SPEC 12, `ui.smooth_scroll`).
    fn smooth_grid_scroll(&mut self, lines: i32) {
        let (Some(key), Some(tab)) = (self.smooth_key(), self.tabs.active_mut()) else {
            return;
        };
        let (anims, seen) = (&mut self.ui_state.anims, &mut tab.scroll_seen);
        tab.session.with_grid(|term, lth| {
            crate::smooth::start_grid(term, anims, key, lines, lth, seen, Instant::now());
        });
        self.schedule_redraw();
    }

    /// Smoothly moves the blocks view from `from` to `to` pixels.
    fn smooth_blocks_scroll(&mut self, from: f32, to: f32) {
        let Some(key) = self.smooth_key() else {
            return;
        };
        if let Some(tab) = self.tabs.active_mut() {
            let anims = &mut self.ui_state.anims;
            crate::smooth::slide_blocks(&mut tab.blocks, anims, key, from, to, Instant::now());
        }
        self.schedule_redraw();
    }

    /// Runs `op` on the active tab's blocks view; with smooth scrolling the
    /// view slides from where it was to where `op` left it.
    fn scroll_blocks_with(&mut self, op: impl FnOnce(&mut crate::blocks::BlockViewport, f32)) {
        let vh = self.block_viewport_rect().h;
        let smooth = self.settings.config.ui.smooth_scroll;
        let Some(key) = self.smooth_key() else {
            return;
        };
        let Some(tab) = self.tabs.active_mut() else {
            return;
        };
        let from = tab.blocks.scroll_y;
        op(&mut tab.blocks, vh);
        let to = tab.blocks.scroll_y;
        if smooth && (to - from).abs() >= 0.5 {
            self.smooth_blocks_scroll(from, to);
        } else {
            self.ui_state.anims.remove(key);
            self.schedule_redraw();
        }
    }

    /// Applies a scrollbar drag or track press: scrolls `target` to
    /// `offset` pixels from the top of its content.
    fn set_scroll_offset(&mut self, target: ScrollTarget, offset: f32) {
        let scale = self.effective_ui_scale();
        let row = |logical: f32| (logical * scale).round();
        match target {
            ScrollTarget::Grid => {
                let cell_h = self.renderer.as_ref().map_or(1.0, |r| r.cell().height);
                let Some(tab) = self.tabs.active() else {
                    return;
                };
                let (history, current) = {
                    let term = tab.session.term().lock();
                    let grid = term.grid();
                    (grid.history_size(), grid.display_offset())
                };
                let top = (offset / cell_h.max(1.0)).round().max(0.0) as usize;
                let wanted = history.saturating_sub(top.min(history));
                let delta = wanted as i64 - current as i64;
                if delta != 0 {
                    self.scroll_viewport(Scroll::Delta(
                        i32::try_from(delta).unwrap_or(if delta > 0 { i32::MAX } else { i32::MIN }),
                    ));
                }
                return;
            }
            ScrollTarget::Blocks => {
                let vh = self.block_viewport_rect().h;
                if let Some(tab) = self.tabs.active_mut() {
                    let by = offset - tab.blocks.scroll_y;
                    tab.blocks.scroll_by(by, vh);
                }
            }
            ScrollTarget::Palette => {
                if let Prompt::Palette(p) = &mut self.prompt {
                    let max = p.filtered.len().saturating_sub(palette::MAX_VISIBLE_ROWS);
                    p.scroll = row_for_offset(offset, row(design::metric_row_h()), max);
                }
            }
            ScrollTarget::HistorySearch => {
                if let Prompt::HistorySearch(s) = &mut self.prompt {
                    let max = s
                        .results_len()
                        .saturating_sub(crate::ui::history_search::MAX_VISIBLE_ROWS);
                    s.scroll = row_for_offset(offset, row(design::metric_row_compact_h()), max);
                }
            }
            ScrollTarget::Completion => {
                if let Some(popup) = &mut self.completion {
                    let max = popup
                        .items
                        .len()
                        .saturating_sub(crate::ui::completion_popup::MAX_VISIBLE_ROWS);
                    popup.scroll = row_for_offset(offset, row(design::metric_row_compact_h()), max);
                }
            }
            ScrollTarget::Settings => {
                if let Some(state) = &mut self.settings_ui {
                    state.scroll = offset.clamp(0.0, state.max_scroll);
                }
            }
            ScrollTarget::Stats => {
                if let Prompt::Stats(state) = &mut self.prompt {
                    state.scroll = offset.clamp(0.0, state.max_scroll);
                }
            }
            ScrollTarget::Viewer => self.viewer_set_offset(offset),
        }
        self.schedule_redraw();
    }

    /// Detects the link under the pointer while Ctrl (Cmd on macOS) is
    /// held: underline it and show the hand pointer. Runs only when the
    /// pointer cell or the modifiers change, so plain output costs nothing.
    fn update_hover_link(&mut self) {
        let mods = Mods::from_winit(&self.modifiers);
        let link = match (self.active_session(), self.pointer.cell) {
            (Some(session), Some((point, _))) if link_modifier(mods) => {
                link_at(&session.term().lock(), point)
            }
            _ => None,
        };
        if link == self.hover_link {
            return;
        }
        let icon = if link.is_some() {
            CursorIcon::Pointer
        } else {
            CursorIcon::Text
        };
        if let Some(window) = &self.window {
            window.set_cursor(icon);
        }
        self.hover_link = link;
        self.schedule_redraw();
    }

    /// Whether mouse events go to the app: it enabled a mouse mode
    /// (1000/1002/1003) and Shift is not held (Shift forces local selection
    /// and scrolling).
    fn app_has_mouse(&self) -> bool {
        let Some(session) = self.active_session() else {
            return false;
        };
        session.mode().intersects(TermMode::MOUSE_MODE)
            && !Mods::from_winit(&self.modifiers).shift()
    }

    /// Reports a mouse event at the pointer's cell to the app. Returns the
    /// viewport cell reported.
    fn report_mouse(
        &self,
        button: Option<MouseButton>,
        action: MouseAction,
    ) -> Option<(usize, usize)> {
        let session = self.active_session()?;
        let (point, _) = self.pointer.cell?;
        let offset = session.term().lock().grid().display_offset();
        let line = usize::try_from(point.line.0 + offset as i32).unwrap_or(0);
        let report = MouseReport {
            button,
            action,
            col: point.column.0,
            line,
            mods: Mods::from_winit(&self.modifiers),
        };
        if let Some(bytes) = encode_mouse(&report, session.mode()) {
            session.write_remote(&bytes);
        }
        Some((point.column.0, line))
    }

    /// Pointer motion: tracks the cell under the pointer, then reports the
    /// motion to the app or extends a local selection.
    fn pointer_moved(&mut self, position: PhysicalPosition<f64>) {
        self.pointer.position = position;
        let motion = Motion {
            position,
            now: Instant::now(),
            px: position.x as f32,
            py: position.y as f32,
        };
        Self::run_stages(POINTER_ORDER, |stage| stage(self, &motion));
    }

    /// The shared scrollbars; a panel's resize handle over them wins.
    fn pointer_scrollbars(&mut self, motion: &Motion) -> bool {
        let Motion { now, px, py, .. } = *motion;
        if let Some((target, offset)) = self.scrollbars.drag_to(py, now) {
            self.set_scroll_offset(target, offset);
            return true;
        }
        // A panel's resize handle wins over a scrollbar along the same
        // edge (the list's or the terminal's, even a hidden one).
        let on_handle = self.resize_handle_at([px, py]);
        if !on_handle && self.scrollbars.hover(px, py) {
            self.schedule_redraw();
        }
        if !on_handle
            && self.scrollbars.over(px, py)
            && !matches!(self.chrome_hit([px, py]), ChromeHit::Resize(_))
        {
            if self.ui_state.on_cursor_leave(now) {
                self.schedule_redraw();
            }
            self.pointer_over_chrome = true;
            if let Some(window) = &self.window {
                window.set_cursor(CursorIcon::Default);
            }
            return true;
        }
        false
    }

    /// The docked browser's edge, the floating panels and the commit graph.
    fn pointer_panel_edges(&mut self, motion: &Motion) -> bool {
        let Motion { px, py, .. } = *motion;
        // The docked browser's edge and the floating panels (SPEC 14).
        if self.browser_resizing {
            self.browser_resize_to(px);
            if let Some(window) = &self.window {
                window.set_cursor(CursorIcon::ColResize);
            }
            return true;
        }
        if self.float_drag_to([px, py]) {
            return true;
        }
        if let Some((start_y, start_h)) = self.scm_graph_drag {
            self.scm_graph_resize_to(start_y, start_h, py);
            if let Some(window) = &self.window {
                window.set_cursor(CursorIcon::RowResize);
            }
            return true;
        }
        false
    }

    /// A side panel being resized.
    fn pointer_side_panel(&mut self, motion: &Motion) -> bool {
        let Motion { position, now, .. } = *motion;
        if let Some((section, start_x, start_w)) = self.panel_resizing {
            use crate::ui::dock::DockSide;
            let eff_scale = self.effective_ui_scale().max(0.1);
            let (surface_w, surface_h, win_scale) =
                self.renderer.as_ref().map_or((1024, 640, 1.0), |r| {
                    let [w, h] = r.surface_size();
                    (w, h, r.scale())
                });
            let delta = (position.x as f32 - start_x) / eff_scale;
            let desired = match self.dock.side_of(section) {
                DockSide::Left => start_w + delta,
                DockSide::Right => start_w - delta,
            };
            // The tools panel only keeps the terminals' room (v0.18.0);
            // Sessions keeps its 160–480 px and 45 % range.
            let clamped = if section == SidebarSection::Files || self.dock.merged {
                let window_w = surface_w as f32 / eff_scale;
                let max = self
                    .dock
                    .max_drag_width(section, window_w, |s| self.dock_shown(s));
                desired.min(max)
            } else {
                sidebar::clamp_width_logical(desired, surface_w as f32, eff_scale)
            };
            self.dock.set_width(section, clamped);
            for (key, side) in [
                (AnimKey::SidebarWidth, DockSide::Left),
                (AnimKey::DockRightWidth, DockSide::Right),
            ] {
                let target = self.dock_target_logical(side, surface_w, eff_scale);
                self.ui_state.anims.set_immediate(key, target, now);
            }
            let dock = self.dock_px(surface_w, eff_scale, now);
            let ed_h = self.renderer.as_ref().map_or(0.0, |r| {
                self.active_editor_height_px(self.active_input_mode(), r.cell().height, eff_scale)
            });
            let insets = self.pane_insets(
                self.settings.config.ui_scale
                    * zoom_factor(self.settings.config.font.size, self.font_zoom),
                win_scale,
                surface_w,
                surface_h,
                dock,
                ed_h,
                self.dock_right_logical,
            );
            if let Some(renderer) = &mut self.renderer {
                renderer.set_insets(insets);
            }
            self.sidebar_resize_pending = true;
            self.session_meta_dirty = true;
            if let Some(window) = &self.window {
                window.set_cursor(CursorIcon::ColResize);
            }
            self.schedule_redraw();
            return true;
        }
        false
    }

    /// A window or a gutter of the mosaic.
    fn pointer_mosaic(&mut self, motion: &Motion) -> bool {
        let Motion { position, .. } = *motion;
        self.mosaic_drag_move([position.x as f32, position.y as f32])
    }

    /// A session dragged in the top tabs or the sidebar.
    fn pointer_session_drag(&mut self, motion: &Motion) -> bool {
        let Motion { position, .. } = *motion;
        let drag_threshold = 6.0 * self.effective_ui_scale();
        if let Some(drag) = &mut self.tab_drag {
            let x = position.x as f32;
            drag.x = x;
            if !drag.active && (x - drag.start_x).abs() >= drag_threshold {
                drag.active = true;
            }
            if drag.active {
                let drag_id = drag.id;
                // The dragged tab's center picks the slot.
                let center = x - drag.grab
                    + self
                        .tab_bar
                        .tab_rects
                        .first()
                        .map_or(0.0, |(_, r)| r.w * 0.5);
                // Within its group: the names of the strip stay in place.
                let group = |id| self.tabs.get(id).map(|t| t.group);
                let target = self
                    .tab_bar
                    .nearest_tab(center)
                    .filter(|&to| group(to) == group(drag_id));
                if let (Some(from), Some(to)) = (
                    self.tabs.index_of(drag_id),
                    target.and_then(|id| self.tabs.index_of(id)),
                ) {
                    self.tabs.reorder(from, to);
                }
                self.schedule_redraw();
                return true;
            }
        }
        if let Some(drag) = &mut self.sidebar_tab_drag {
            let y = position.y as f32;
            drag.y = y;
            if !drag.active && (y - drag.start_y).abs() >= drag_threshold {
                drag.active = true;
            }
            if drag.active {
                let drag_id = drag.id;
                // The dragged row's center picks the slot.
                let center = y - drag.grab
                    + self
                        .sidebar
                        .item_rects
                        .first()
                        .map_or(0.0, |(_, r)| r.h * 0.5);
                let target = self.sidebar.nearest_session(center);
                if let (Some(from), Some(to)) = (
                    self.tabs.index_of(drag_id),
                    target.and_then(|id| self.tabs.index_of(id)),
                ) {
                    self.tabs.reorder(from, to);
                }
                self.schedule_redraw();
                return true;
            }
        }
        false
    }

    /// Every other drag: files, clients, editor, selections.
    fn pointer_drags(&mut self, motion: &Motion) -> bool {
        let Motion { position, .. } = *motion;
        let drag_threshold = 6.0 * self.effective_ui_scale();
        if self.files_drag_move([position.x as f32, position.y as f32], drag_threshold) {
            return true;
        }
        if self.api_drag([position.x as f32, position.y as f32]) {
            return true;
        }
        #[cfg(feature = "sql")]
        if self.sql_drag([position.x as f32, position.y as f32]) {
            return true;
        }
        if self.editor_problems_resize_move(position.y as f32) {
            return true;
        }
        if self.editor_tab_drag_move(position.x as f32, drag_threshold) {
            return true;
        }
        if self.color_drag([position.x as f32, position.y as f32]) {
            return true;
        }
        if self.viewer_dragging {
            self.viewer_drag([position.x as f32, position.y as f32]);
            return true;
        }
        if self.files_inline_drag(position.x as f32) {
            return true;
        }
        if self.scm_message_dragging {
            self.scm_message_drag([position.x as f32, position.y as f32]);
            return true;
        }
        if self.editor_dragging {
            let px = position.x as f32;
            let py = position.y as f32;
            if let Some(tab) = self.tabs.active_mut() {
                let (line, col) = hit_test_line_col(&tab.editor_layout, px, py);
                tab.editor.set_cursor_at_line_col(line, col, true);
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The window's own borders.
    fn pointer_window_border(&mut self, motion: &Motion) -> bool {
        let Motion { position, now, .. } = *motion;
        if let ChromeHit::Resize(dir) = self.chrome_hit([position.x as f32, position.y as f32]) {
            let ui_out = self.ui_state.on_cursor_leave(now);
            if ui_out {
                self.schedule_redraw();
            }
            self.pointer_over_chrome = true;
            if let Some(window) = &self.window {
                window.set_cursor(chrome::resize_cursor(dir));
            }
            return true;
        }
        false
    }

    /// What is under the pointer in xlr8's own surface.
    fn pointer_hover(&mut self, motion: &Motion) -> bool {
        let Motion { position, now, .. } = *motion;
        let ui_out = self
            .ui_state
            .on_cursor_move([position.x as f32, position.y as f32], now);
        self.on_viewer_hover_move([position.x as f32, position.y as f32], now);
        if let Some(menu) = &mut self.app_menu
            && let Some(WidgetId::ContextMenuItem(idx)) = self.ui_state.hovered
            && menu.selected != usize::from(idx)
        {
            menu.select(usize::from(idx));
            self.schedule_redraw();
        }
        if let Prompt::ContextMenu(menu) = &mut self.prompt
            && let Some(WidgetId::ContextMenuItem(idx)) = self.ui_state.hovered
            && menu.menu.selected != usize::from(idx)
        {
            menu.menu.select(usize::from(idx));
            self.schedule_redraw();
        }
        if let Prompt::SettingsMenu(menu) = &mut self.prompt
            && let Some(WidgetId::ContextMenuItem(idx)) = self.ui_state.hovered
            && menu.menu.selected != usize::from(idx)
        {
            menu.menu.select(usize::from(idx));
            self.schedule_redraw();
        }
        #[cfg(feature = "sql")]
        if let Prompt::SqlMenu(menu) = &mut self.prompt
            && let Some(WidgetId::ContextMenuItem(idx)) = self.ui_state.hovered
            && menu.menu.selected != usize::from(idx)
        {
            menu.menu.select(usize::from(idx));
            self.schedule_redraw();
        }
        if let Prompt::ApiMenu(menu) = &mut self.prompt
            && let Some(WidgetId::ContextMenuItem(idx)) = self.ui_state.hovered
            && menu.menu.selected != usize::from(idx)
        {
            menu.menu.select(usize::from(idx));
            self.schedule_redraw();
        }
        if let Prompt::BrowserMenu(menu) = &mut self.prompt
            && let Some(WidgetId::BrowserMenuItem(idx)) = self.ui_state.hovered
            && menu.selected != usize::from(idx)
        {
            menu.selected = usize::from(idx);
            self.schedule_redraw();
        }
        if let Prompt::ProfileMenu(menu) = &mut self.prompt
            && let Some(WidgetId::ProfileMenuItem(idx)) = self.ui_state.hovered
            && idx < menu.profiles.len()
            && menu.selected != idx
        {
            menu.selected = idx;
            self.schedule_redraw();
        }
        if let Prompt::Palette(palette) = &mut self.prompt
            && let Some(WidgetId::PaletteItem(idx)) = self.ui_state.hovered
            && idx < palette.filtered.len()
            && palette.selected != idx
        {
            palette.selected = idx;
            self.schedule_redraw();
        }
        let hovered_toast = match self.ui_state.hovered {
            Some(
                WidgetId::ToastBody(id) | WidgetId::ToastClose(id) | WidgetId::ToastAction(id),
            ) => Some(id),
            _ => None,
        };
        self.toasts.set_hovered(hovered_toast, now);
        if ui_out.redraw {
            self.schedule_redraw();
        }
        if let Some(json) = self.settings_ui.as_mut().and_then(|s| s.json.as_mut())
            && json.dragging
        {
            json.pointer(position.x as f32, position.y as f32, true, false);
            self.schedule_redraw();
        }
        if let Some(state) = &mut self.settings_ui
            && let Some(outcome) = state.drag_color(position.x as f32)
        {
            self.run_settings_side_effects(outcome);
        }
        if let Some(state) = &mut self.settings_ui
            && state.drag_to(position.x as f32)
        {
            self.schedule_redraw();
        }
        if self.settings_ui.is_some() {
            // The settings screen covers the terminals: no terminal hover.
            self.pointer_over_chrome = true;
            if let Some(window) = &self.window {
                window.set_cursor(if ui_out.over_ui {
                    ui_out.cursor
                } else {
                    CursorIcon::Default
                });
            }
            return true;
        }
        // Block actions show while the pointer is over a block: redraw when
        // it moves to another one.
        let block = if self.blocks_view_active() {
            let area = self.block_viewport_rect();
            let (x, y) = (position.x as f32, position.y as f32);
            self.tabs
                .active()
                .filter(|_| area.contains(x, y))
                .and_then(|tab| tab.blocks.block_at(y - area.y))
        } else {
            None
        };
        if block != self.hovered_block {
            self.hovered_block = block;
            self.schedule_redraw();
        }
        if ui_out.over_ui
            || self.in_chrome_bars(position.x as f32, position.y as f32)
            || self.viewer_active()
        {
            self.pointer_over_chrome = true;
            if let Some(window) = &self.window {
                window.set_cursor(if ui_out.over_ui {
                    ui_out.cursor
                } else {
                    CursorIcon::Default
                });
            }
            return true;
        }
        if self.pointer_over_chrome {
            self.pointer_over_chrome = false;
            if let Some(window) = &self.window {
                window.set_cursor(if self.hover_link.is_some() {
                    CursorIcon::Pointer
                } else {
                    CursorIcon::Text
                });
            }
        }
        false
    }

    /// The terminal: links, reports to the program and selection.
    fn pointer_terminal(&mut self, motion: &Motion) -> bool {
        let Motion { position, .. } = *motion;
        let cell = if self.blocks_view_active() {
            let area = self.block_viewport_rect();
            let ui_scale = self.effective_ui_scale();
            let (Some(tab), Some(renderer)) = (self.tabs.active(), &self.renderer) else {
                return true;
            };
            let cell_m = renderer.cell();
            let metrics = BlockMetrics::scaled(cell_m.height, ui_scale);
            let output_x = block_output_x(area, ui_scale);
            let lines_to_history = tab
                .session
                .command_log()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .lines_to_history();
            let term = tab.session.term().lock();
            let history_size = term.grid().history_size();
            let screen_lines = term.screen_lines();
            let cols = term.columns();
            drop(term);
            match pixel_to_block_cell(
                position,
                output_x,
                area.y,
                area.h,
                cell_m.width,
                cols,
                &tab.blocks,
                metrics,
                lines_to_history,
                history_size,
                screen_lines,
            ) {
                Some(c) => c,
                None => {
                    self.pointer.cell = None;
                    self.update_hover_link();
                    return true;
                }
            }
        } else {
            let (Some(session), Some(renderer)) = (self.active_session(), &self.renderer) else {
                return true;
            };
            let offset = session.term().lock().grid().display_offset();
            pixel_to_cell(position, renderer.layout(), session.size(), offset)
        };
        let Some(session) = self.active_session() else {
            return true;
        };
        let offset = session.term().lock().grid().display_offset();
        // Motion is only handled when the cell changes.
        if self.pointer.cell == Some(cell) {
            return true;
        }
        self.pointer.cell = Some(cell);
        self.update_hover_link();
        let Some(session) = self.active_session() else {
            return true;
        };

        let pressed = self.pointer.pressed;
        if self.pointer.press_reported || (pressed.is_none() && self.app_has_mouse()) {
            let mode = session.mode();
            let wanted = mode.contains(TermMode::MOUSE_MOTION)
                || (mode.contains(TermMode::MOUSE_DRAG) && pressed.is_some());
            let viewport = (
                cell.0.column.0,
                (cell.0.line.0 + offset as i32).max(0) as usize,
            );
            if wanted && self.pointer.last_reported != Some(viewport) {
                self.pointer.last_reported = self.report_mouse(pressed, MouseAction::Motion);
            }
            return true;
        }

        // Dragging with the left button extends the selection.
        if pressed == Some(MouseButton::Left) {
            let mut term = session.term().lock();
            if let Some(selection) = &mut term.selection {
                selection.update(cell.0, cell.1);
                drop(term);
                self.schedule_redraw();
            }
        }
        false
    }

    /// Mouse buttons: reported to the app when it has the mouse; otherwise
    /// the left button selects, the right one copies or pastes and, on
    /// Linux, the middle one pastes PRIMARY.
    fn mouse_input(
        &mut self,
        state: ElementState,
        button: WinitMouseButton,
        event_loop: &ActiveEventLoop,
    ) {
        let button = match button {
            WinitMouseButton::Left => MouseButton::Left,
            WinitMouseButton::Middle => MouseButton::Middle,
            WinitMouseButton::Right => MouseButton::Right,
            _ => return,
        };
        let pressed = state == ElementState::Pressed;
        let pos = [
            self.pointer.position.x as f32,
            self.pointer.position.y as f32,
        ];
        let click = Click {
            pressed,
            button,
            pos,
        };
        Self::run_stages(MOUSE_ORDER, |stage| stage(self, &click, event_loop));
    }

    /// Closing (SPEC 14): only the window's own controls work.
    fn mouse_closing(&mut self, click: &Click, event_loop: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        // Closing (SPEC 14): only the window's own controls work.
        if !self.shutdown.is_running() {
            if pressed && button == MouseButton::Left && self.custom_chrome() {
                match self.chrome_hit(pos) {
                    ChromeHit::Close => self.window_button(WindowButton::Close, event_loop),
                    ChromeHit::Minimize => self.window_button(WindowButton::Minimize, event_loop),
                    ChromeHit::None => {}
                    other => {
                        self.chrome_press(other, Instant::now());
                    }
                }
            }
            return true;
        }
        false
    }

    /// The application menu.
    fn mouse_app_menu(&mut self, click: &Click, event_loop: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        if pressed && self.app_menu.is_some() {
            self.app_menu_press(pos, button == MouseButton::Left, event_loop);
            return true;
        }
        false
    }

    /// `Kill process` and Remote's questions, also over Settings.
    fn mouse_remote_question(&mut self, click: &Click, event_loop: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        // Remote (SPEC 29), before Settings takes the clicks: a phone pairs
        // while its page is open.
        if matches!(self.prompt, Prompt::KillConfirm(_)) {
            if pressed && button == MouseButton::Left {
                let hit = self
                    .ui_state
                    .hit_test(pos[0], pos[1])
                    .filter(|h| h.enabled)
                    .map(|h| h.id);
                if let Some(WidgetId::ConfirmButton(button)) = hit {
                    self.kill_confirm_button(button);
                }
            }
            return true;
        }
        if matches!(self.prompt, Prompt::RemoteConfirm(_)) {
            if pressed && button == MouseButton::Left {
                let hit = self
                    .ui_state
                    .hit_test(pos[0], pos[1])
                    .filter(|h| h.enabled)
                    .map(|h| h.id);
                if let Some(WidgetId::ConfirmButton(button)) = hit {
                    self.remote_confirm_button(button, event_loop);
                }
            }
            return true;
        }
        false
    }

    /// Remote's indicator and its `Take back` button.
    fn mouse_remote_widgets(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        if pressed
            && button == MouseButton::Left
            && matches!(self.prompt, Prompt::None)
            && let Some(hit) = self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id)
            && matches!(hit, WidgetId::RemoteIndicator | WidgetId::RemoteTakeBack)
        {
            if hit == WidgetId::RemoteIndicator {
                self.open_remote_indicator();
            } else {
                self.remote_release_size();
            }
            return true;
        }
        false
    }

    /// The shared scrollbars (SPEC 12).
    fn mouse_scrollbars(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        // The shared scrollbars (SPEC 12): the thumb drags, the track pages.
        if button == MouseButton::Left {
            if pressed {
                let on_border = matches!(self.chrome_hit(pos), ChromeHit::Resize(_));
                if !on_border
                    && !self.resize_handle_at(pos)
                    && let Some((target, offset)) =
                        self.scrollbars.press(pos[0], pos[1], Instant::now())
                {
                    if let Some(offset) = offset {
                        self.set_scroll_offset(target, offset);
                    }
                    self.schedule_redraw();
                    return true;
                }
            } else if self.scrollbars.release() {
                self.schedule_redraw();
                return true;
            }
        }
        false
    }

    /// The settings screen.
    fn mouse_settings(&mut self, click: &Click, event_loop: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        // Settings take the terminals' place (v0.19.0) and stay until their
        // close button, `Esc` or their top bar button: a press on a panel, a
        // session or the top bar does its own thing and leaves them open.
        // The title bar and the window's borders keep working too.
        let outside_settings = self.settings_ui.as_ref().is_some_and(|state| {
            !state.area.contains(pos[0], pos[1]) && self.chrome_hit(pos) == ChromeHit::None
        });
        if self.settings_ui.is_some() && !outside_settings {
            // Resize borders stay live along the screen's edges.
            if button == MouseButton::Left && self.custom_chrome() {
                let hit = self.chrome_hit(pos);
                if hit != ChromeHit::None {
                    if pressed {
                        match hit {
                            ChromeHit::Minimize => {
                                self.window_button(WindowButton::Minimize, event_loop)
                            }
                            ChromeHit::MaximizeRestore => {
                                self.window_button(WindowButton::MaximizeRestore, event_loop)
                            }
                            ChromeHit::Close => self.window_button(WindowButton::Close, event_loop),
                            other => {
                                self.chrome_press(other, Instant::now());
                            }
                        }
                    }
                    return true;
                }
            }
            self.settings_mouse(pressed, button, pos, event_loop);
            return true;
        }
        false
    }

    /// The close dialog and the questions of Source Control and the API client.
    fn mouse_question(&mut self, click: &Click, event_loop: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        // The close dialog takes every click (SPEC 14).
        if matches!(self.prompt, Prompt::CloseConfirm(_)) {
            if pressed && button == MouseButton::Left {
                let hit = self
                    .ui_state
                    .hit_test(pos[0], pos[1])
                    .filter(|h| h.enabled)
                    .map(|h| h.id);
                if let Some(WidgetId::CloseDialogButton(button)) = hit {
                    self.close_dialog_button(button, event_loop);
                }
            }
            return true;
        }
        // So does a Source Control question (SPEC 17).
        if matches!(self.prompt, Prompt::ScmConfirm(_)) {
            if pressed && button == MouseButton::Left {
                let hit = self
                    .ui_state
                    .hit_test(pos[0], pos[1])
                    .filter(|h| h.enabled)
                    .map(|h| h.id);
                if let Some(WidgetId::ConfirmButton(button)) = hit {
                    self.scm_confirm_button(button);
                }
            }
            return true;
        }
        if matches!(self.prompt, Prompt::ApiConfirm(_)) {
            if pressed && button == MouseButton::Left {
                let hit = self
                    .ui_state
                    .hit_test(pos[0], pos[1])
                    .filter(|h| h.enabled)
                    .map(|h| h.id);
                if let Some(WidgetId::ConfirmButton(button)) = hit {
                    self.api_confirm_button(button);
                }
            }
            return true;
        }
        false
    }

    /// The menus and dialogs of the SQL and API clients.
    fn mouse_clients(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        #[cfg(feature = "sql")]
        if self.sql_mouse(pressed, button, pos) {
            return true;
        }
        if pressed && matches!(self.prompt, Prompt::ApiMenu(_)) {
            self.api_menu_press(pos, button == MouseButton::Left);
            return true;
        }
        if pressed
            && button == MouseButton::Right
            && let Some(WidgetId::Api(widget)) =
                self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id)
            && self.api_right_press(widget, pos)
        {
            return true;
        }
        if matches!(self.prompt, Prompt::ApiDialog(_)) {
            if pressed
                && button == MouseButton::Left
                && let Some(WidgetId::Api(widget)) =
                    self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id)
            {
                self.api_press(widget, pos);
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The questions of Files and the code editor.
    fn mouse_file_question(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        if matches!(self.prompt, Prompt::FilesConfirm(_)) {
            if pressed && button == MouseButton::Left {
                let hit = self
                    .ui_state
                    .hit_test(pos[0], pos[1])
                    .filter(|h| h.enabled)
                    .map(|h| h.id);
                if let Some(WidgetId::ConfirmButton(button)) = hit {
                    self.files_confirm_button(button);
                }
            }
            return true;
        }
        if matches!(self.prompt, Prompt::EditorConfirm(_)) {
            if pressed && button == MouseButton::Left {
                let hit = self
                    .ui_state
                    .hit_test(pos[0], pos[1])
                    .filter(|h| h.enabled)
                    .map(|h| h.id);
                if let Some(WidgetId::ConfirmButton(button)) = hit {
                    self.editor_confirm_button(button);
                }
            }
            return true;
        }
        false
    }

    /// The welcome screen.
    fn mouse_welcome(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        // The welcome screen takes every click; `Get started` closes it.
        if matches!(self.prompt, Prompt::Welcome(_)) {
            if pressed && button == MouseButton::Left {
                let hit = self
                    .ui_state
                    .hit_test(pos[0], pos[1])
                    .filter(|h| h.enabled)
                    .map(|h| h.id);
                if hit == Some(WidgetId::WelcomeStart) {
                    self.dismiss_welcome();
                }
            }
            return true;
        }
        false
    }

    /// Fields that a press elsewhere leaves. Takes nothing.
    fn mouse_leave_fields(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click { pressed, pos, .. } = *click;
        if pressed && matches!(self.prompt, Prompt::RenameTab { .. }) {
            self.commit_rename_tab();
        }
        // A press in xlr8's own surface takes the keyboard back from the
        // browser's page (SPEC 14); one outside the address field or the
        // floating explorer's search leaves them.
        if pressed {
            self.browser_focus_back();
            // A press on a floating panel brings it to the front.
            if self.explorer_floating() && self.explorer_float_rect.contains(pos[0], pos[1]) {
                self.float_front = crate::ui::float::PanelKind::Explorer;
            } else if self.browser.mode == crate::ui::float::PanelMode::Floating
                && self.browser_layout.panel.contains(pos[0], pos[1])
            {
                self.float_front = crate::ui::float::PanelKind::Browser;
            }
            let hit = self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id);
            if matches!(self.prompt, Prompt::BrowserUrl)
                && hit
                    != Some(WidgetId::Browser(
                        crate::ui::browser_panel::BrowserPart::Url,
                    ))
            {
                self.prompt = Prompt::None;
                self.browser.field = None;
                self.schedule_redraw();
            }
            if matches!(self.prompt, Prompt::FloatSearch) && hit != Some(WidgetId::FloatSearch) {
                self.prompt = Prompt::None;
                self.schedule_redraw();
            }
        }
        // A press outside the sidebar's search field leaves it (the filter
        // stays).
        if pressed
            && matches!(self.prompt, Prompt::SidebarSearch)
            && !matches!(
                self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id),
                Some(WidgetId::PanelSearch(_))
            )
        {
            self.prompt = Prompt::None;
            self.schedule_redraw();
        }
        false
    }

    /// The commit message box.
    fn mouse_commit_message(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        // A press in the commit message box places its cursor and gives it
        // the keyboard; a right click opens its context menu preserving selection;
        // a press elsewhere takes the keyboard from it.
        if pressed && matches!(button, MouseButton::Left | MouseButton::Right) {
            let on_box = self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id)
                == Some(WidgetId::ScmMessageBox);
            if on_box {
                if button == MouseButton::Right {
                    self.open_scm_message_menu(Rect::new(pos[0], pos[1], 0.0, 0.0));
                } else {
                    self.scm_message_press(pos);
                }
                return true;
            }
        }
        if pressed && matches!(self.prompt, Prompt::ScmMessage) {
            self.prompt = Prompt::None;
            self.schedule_redraw();
        }
        false
    }

    /// Lists that a press elsewhere leaves. Takes nothing.
    fn mouse_leave_lists(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click { pressed, pos, .. } = *click;
        // The Source Control list keeps it only for presses on its rows.
        if pressed
            && matches!(self.prompt, Prompt::ScmList)
            && !matches!(
                self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id),
                Some(
                    WidgetId::ScmFile(_)
                        | WidgetId::ScmSectionHeader(_)
                        | WidgetId::ScmRefresh
                        | WidgetId::ScmRowAction(..)
                        | WidgetId::ScmSectionAction(..)
                )
            )
        {
            self.prompt = Prompt::None;
            self.schedule_redraw();
        }
        // The API tree keeps the keyboard only for presses on the client.
        if pressed
            && matches!(self.prompt, Prompt::ApiTree)
            && !matches!(
                self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id),
                Some(WidgetId::Api(_))
            )
        {
            self.sidebar.api.rename = None;
            self.sidebar.api.filter_focused = false;
            self.prompt = Prompt::None;
            self.schedule_redraw();
        }
        false
    }

    /// The inline create or rename field of Files.
    fn mouse_files_edit(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        // A press in the Files inline create/rename field places its cursor or
        // selects; a right click opens its menu.
        if pressed
            && matches!(self.prompt, Prompt::FilesInlineEdit)
            && self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id)
                == Some(WidgetId::FilesInlineInput)
        {
            match button {
                MouseButton::Left => self.files_inline_press(pos[0]),
                MouseButton::Right => {
                    self.open_inline_edit_menu(Rect::new(pos[0], pos[1], 0.0, 0.0));
                }
                _ => {}
            }
            return true;
        }
        // Clicking outside it cancels it.
        if pressed
            && matches!(self.prompt, Prompt::FilesInlineEdit)
            && self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id)
                != Some(WidgetId::FilesInlineInput)
        {
            self.files_cancel_inline_edit(false);
        }
        if pressed
            && matches!(self.prompt, Prompt::ProjectSearch)
            && !matches!(
                self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id),
                Some(WidgetId::Search(_))
            )
        {
            self.prompt = Prompt::None;
            self.schedule_redraw();
        }
        // Likewise the Files tree keeps the keyboard only for presses on it.
        if pressed
            && matches!(self.prompt, Prompt::FilesTree)
            && !matches!(
                self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id),
                Some(
                    WidgetId::FileRow(_)
                        | WidgetId::FilesRepoRoot
                        | WidgetId::FilesHeaderAction(_)
                        | WidgetId::FilesListBg
                )
            )
        {
            self.prompt = Prompt::None;
            self.schedule_redraw();
        }
        false
    }

    /// The menu of terminals.
    fn mouse_profile_menu(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        if pressed && matches!(self.prompt, Prompt::ProfileMenu(_)) {
            let hit_id = self
                .ui_state
                .hit_test(pos[0], pos[1])
                .filter(|h| h.enabled)
                .map(|h| h.id);
            if button == MouseButton::Left
                && let Some(WidgetId::ProfileMenuItem(idx)) = hit_id
            {
                if let Prompt::ProfileMenu(menu) = std::mem::replace(&mut self.prompt, Prompt::None)
                {
                    self.pick_profile(menu, idx);
                }
                self.schedule_redraw();
                return true;
            }
            // Any click outside the menu closes it.
            let inside = matches!(&self.prompt, Prompt::ProfileMenu(m) if m.menu_rect.contains(pos[0], pos[1]));
            if !inside {
                self.prompt = Prompt::None;
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The completion popup.
    fn mouse_completion(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        // Completion popup: a click on a row accepts it, anywhere else closes
        // the popup and is handled as usual.
        if pressed && let Some(popup) = &self.completion {
            let hit_id = self
                .ui_state
                .hit_test(pos[0], pos[1])
                .filter(|h| h.enabled)
                .map(|h| h.id);
            if let Some(WidgetId::CompletionItem(row)) = hit_id {
                if button == MouseButton::Left {
                    let item = popup.items.get(popup.index_of_row(row)).cloned();
                    self.completion = None;
                    if let Some(item) = item {
                        self.apply_completion(&item);
                    }
                }
                return true;
            }
            if !popup.rect.contains(pos[0], pos[1]) {
                self.completion = None;
                self.schedule_redraw();
            }
        }
        false
    }

    /// The Stats view (v0.16.0).
    fn mouse_stats(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click { pressed, pos, .. } = *click;
        // The Stats view (v0.16.0) takes the terminal's place: a press in it
        // is its own; a press elsewhere (a panel, a session, the top bar)
        // goes on as usual and leaves it open until its close button, `Esc`
        // or its top bar button.
        if pressed && let Prompt::Stats(state) = &self.prompt {
            let hit = self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id);
            if state.modal_rect.contains(pos[0], pos[1]) {
                match hit {
                    Some(WidgetId::StatsNav(i)) => {
                        if let Prompt::Stats(state) = &mut self.prompt {
                            state.select(StatsPage::from_index(i));
                        }
                    }
                    Some(WidgetId::StatsTab(i)) => {
                        if let Prompt::Stats(state) = &mut self.prompt {
                            state.select_tab(i);
                        }
                    }
                    Some(WidgetId::StatsClose) => self.prompt = Prompt::None,
                    _ => {}
                }
                self.schedule_redraw();
                return true;
            }
        }
        false
    }

    /// The `Ctrl+R` search.
    fn mouse_history_search(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        if pressed && let Prompt::HistorySearch(state) = &self.prompt {
            let hit_id = self
                .ui_state
                .hit_test(pos[0], pos[1])
                .filter(|h| h.enabled)
                .map(|h| h.id);
            if let Some(WidgetId::HistorySearchItem(row)) = hit_id {
                if button == MouseButton::Left {
                    let command = state
                        .result(self.suggest.history(), state.index_of_row(row))
                        .map(|e| e.command.clone());
                    let tab_id = state.tab;
                    self.prompt = Prompt::None;
                    if let Some(command) = command {
                        self.set_editor_text(tab_id, &command);
                    }
                }
                return true;
            }
            if !state.rect.contains(pos[0], pos[1]) {
                self.prompt = Prompt::None;
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The branch picker.
    fn mouse_branch_picker(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        if pressed && matches!(self.prompt, Prompt::BranchPicker(_)) {
            if button == MouseButton::Left {
                self.branch_picker_press(pos);
            } else {
                self.prompt = Prompt::None;
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The palette.
    fn mouse_palette(&mut self, click: &Click, event_loop: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        if pressed && matches!(self.prompt, Prompt::Palette(_)) {
            let hit_id = self
                .ui_state
                .hit_test(pos[0], pos[1])
                .filter(|h| h.enabled)
                .map(|h| h.id);
            if button == MouseButton::Left
                && let Some(WidgetId::Utility(part)) = hit_id
            {
                self.utility_press(part);
                return true;
            }
            if button == MouseButton::Left
                && let Some(WidgetId::PaletteField(idx)) = hit_id
            {
                if let Prompt::Palette(palette) = &mut self.prompt
                    && let Some(form) = &mut palette.form
                {
                    if !form.press_part(idx) {
                        form.focus = idx;
                    }
                    self.schedule_redraw();
                }
                return true;
            }
            if button == MouseButton::Left
                && let Some(WidgetId::PaletteButton(idx)) = hit_id
                && let Some(&pressed) = PaletteButton::ALL.get(idx)
            {
                self.palette_press(pressed, event_loop);
                return true;
            }
            if button == MouseButton::Left
                && let Some(WidgetId::PaletteItem(idx)) = hit_id
            {
                if let Prompt::Palette(palette) = &mut self.prompt {
                    palette.select(idx);
                }
                if self.palette_needs_confirm() {
                    return true;
                }
                let new = self.modifiers.state().control_key();
                self.palette_run(event_loop, new);
                return true;
            }
            let inside =
                matches!(&self.prompt, Prompt::Palette(p) if p.modal_rect.contains(pos[0], pos[1]));
            if !inside {
                self.prompt = Prompt::None;
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// A middle click on a tab closes it.
    fn mouse_middle(&mut self, click: &Click, event_loop: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        // Middle-click on a tab closes it immediately.
        if pressed
            && button == MouseButton::Middle
            && let Some(hit) = self.ui_state.hit_test(pos[0], pos[1])
        {
            match hit.id {
                WidgetId::Tab(id)
                | WidgetId::TabClose(id)
                | WidgetId::SidebarTab(id)
                | WidgetId::SidebarTabClose(id) => {
                    self.request_close_tab(id, event_loop);
                    return true;
                }
                WidgetId::EditorTab(pane, idx) | WidgetId::EditorTabClose(pane, idx) => {
                    self.editor_tab_close(pane, usize::from(idx));
                    return true;
                }
                WidgetId::SidebarWindow(id, file) | WidgetId::SidebarWindowClose(id, file) => {
                    self.close_session_window(id, usize::from(file), event_loop);
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    /// The menus that are open.
    fn mouse_menus(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        if pressed && matches!(self.prompt, Prompt::ContextMenu(_)) {
            self.context_menu_press(pos, button == MouseButton::Left);
            return true;
        }
        if pressed && matches!(self.prompt, Prompt::Forwards(_)) {
            self.forwards_press(pos);
            return true;
        }
        if pressed && matches!(self.prompt, Prompt::BrowserMenu(_)) {
            self.browser_menu_press(pos, button == MouseButton::Left);
            return true;
        }
        false
    }

    /// A right click opens the menu of what is under it.
    fn mouse_right(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        // Right-click on a Files or Changes row opens its context menu.
        if pressed
            && button == MouseButton::Right
            && let Some(hit) = self.ui_state.hit_test(pos[0], pos[1]).cloned()
            && matches!(
                hit.id,
                WidgetId::FileRow(_)
                    | WidgetId::FileHit(_)
                    | WidgetId::FilesListBg
                    | WidgetId::ScmFile(_)
            )
        {
            let anchor = Rect::new(pos[0], pos[1], 0.0, 0.0);
            self.open_row_menu(hit.id, anchor);
            return true;
        }
        // The text of an API window has its own menu.
        if pressed
            && button == MouseButton::Right
            && self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id) == Some(WidgetId::ViewerText)
            && self.api_text_menu(pos)
        {
            return true;
        }
        // Right-click on the viewer's text opens its menu.
        if pressed
            && button == MouseButton::Right
            && matches!(
                self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id),
                Some(WidgetId::ViewerText | WidgetId::ViewerTip(_) | WidgetId::ViewerImage)
            )
        {
            self.open_viewer_menu(pos);
            return true;
        }
        // Right-click on a side panel's header: where it goes, how it closes.
        if pressed
            && button == MouseButton::Right
            && !self.solo_tools()
            && let Some(section) = self.sidebar.header_at(pos)
        {
            self.open_panel_menu(section, pos);
            return true;
        }
        // Right-click on a session (sidebar row or top tab): its menu.
        if pressed
            && button == MouseButton::Right
            && let Some(hit) = self.ui_state.hit_test(pos[0], pos[1]).cloned()
            && let WidgetId::Tab(id)
            | WidgetId::SidebarTab(id)
            | WidgetId::SidebarWindow(id, _)
            | WidgetId::Pane(id, crate::ui::mosaic::PanePart::Header) = hit.id
        {
            self.open_session_menu(id, Rect::new(pos[0], pos[1], 0.0, 0.0));
            return true;
        }
        // The same on the title bar of its own window.
        if pressed
            && button == MouseButton::Right
            && let Some(detach_ui::DetachKind::Tab(id)) = self.solo
            && pos[1] < topbar::height_px(self.effective_ui_scale())
        {
            self.open_session_menu(id, Rect::new(pos[0], pos[1], 0.0, 0.0));
            return true;
        }
        // Right-click on a group's header: its menu.
        // Right-click on a task of the Project tab: its menu.
        if pressed
            && button == MouseButton::Right
            && let Some(hit) = self.ui_state.hit_test(pos[0], pos[1]).map(|h| h.id)
            && let WidgetId::Project(hit) = hit
            && self.project_row_menu(hit, pos)
        {
            return true;
        }
        if pressed
            && button == MouseButton::Right
            && let Some(hit) = self.ui_state.hit_test(pos[0], pos[1]).cloned()
            && let WidgetId::SessionGroup(group) = hit.id
        {
            self.open_group_menu(group, Rect::new(pos[0], pos[1], 0.0, 0.0));
            return true;
        }
        // Right-click on `+` / `▾` opens the profile menu.
        if pressed
            && button == MouseButton::Right
            && let Some(hit) = self.ui_state.hit_test(pos[0], pos[1]).cloned()
            && matches!(hit.id, WidgetId::NewTab | WidgetId::NewTabMenu)
        {
            self.open_profile_menu(Some(hit.rect));
            return true;
        }
        false
    }

    /// xlr8's own surface: what is under the pointer takes the click.
    fn mouse_left(&mut self, click: &Click, event_loop: &ActiveEventLoop) -> bool {
        let Click {
            pressed,
            button,
            pos,
        } = *click;
        if button != MouseButton::Left {
            self.in_chrome_bars(pos[0], pos[1])
        } else if pressed {
            self.left_press(pos)
        } else {
            self.left_release(pos, event_loop)
        }
    }

    /// The left button goes down on xlr8's own surface.
    fn left_press(&mut self, pos: [f32; 2]) -> bool {
        let now = Instant::now();
        let hit_id = self
            .ui_state
            .hit_test(pos[0], pos[1])
            .filter(|h| h.enabled)
            .map(|h| h.id);
        // Custom decorations: resize borders win over everything;
        // the free title bar moves the window.
        let chrome_hit = self.chrome_hit(pos);
        if matches!(chrome_hit, ChromeHit::Resize(_))
            || (chrome_hit == ChromeHit::Drag && hit_id.is_none())
        {
            self.chrome_press(chrome_hit, now);
            return true;
        }
        if !matches!(hit_id, Some(WidgetId::EditorColor(_))) {
            self.close_color();
        }
        if self.ui_state.on_mouse_down(pos, now) {
            match hit_id {
                Some(WidgetId::EditorColor(part)) => self.color_press(part, pos),
                Some(WidgetId::PanelResize(section)) => {
                    self.panel_resizing = Some((section, pos[0], self.dock.width(section)));
                }
                Some(WidgetId::ScmGraphResize) => {
                    self.scm_graph_drag = Some((pos[1], self.sidebar.scm.graph.height));
                }
                Some(WidgetId::Browser(crate::ui::browser_panel::BrowserPart::Resize)) => {
                    self.browser_resizing = true;
                }
                Some(WidgetId::Browser(_)) => {
                    self.float_front = crate::ui::float::PanelKind::Browser;
                }
                Some(WidgetId::Float(kind, part)) => self.float_press(kind, part, pos),
                Some(WidgetId::Pane(id, part)) => self.pane_press(id, part, pos),
                // A header button acts on the focused window: focus
                // the one it was pressed in.
                Some(WidgetId::ViewerAction(_)) => {
                    if let Some(id) = self.mosaic.pane_at(pos[0], pos[1])
                        && self.tabs.active_id() != Some(id)
                    {
                        self.focus_pane(id);
                    }
                }
                Some(WidgetId::MosaicGutter(i)) => self.gutter_press(i),
                Some(WidgetId::Tab(id)) => {
                    let is_double = self.last_tab_click.is_some_and(|(t, last_id)| {
                        last_id == id
                            && now.saturating_duration_since(t)
                                < Duration::from_millis(MULTI_CLICK_MS)
                    });
                    if is_double {
                        self.last_tab_click = None;
                        self.tab_drag = None;
                        self.start_rename_tab(id);
                        return true;
                    }
                    self.last_tab_click = Some((now, id));
                    if self.tabs.activate_id(id) {
                        self.on_active_tab_changed();
                    }
                    let grab = self
                        .tab_bar
                        .tab_rects
                        .iter()
                        .find(|(t, _)| *t == id)
                        .map_or(0.0, |(_, r)| pos[0] - r.x);
                    self.tab_drag = Some(TabDrag {
                        id,
                        start_x: pos[0],
                        active: false,
                        grab,
                        x: pos[0],
                    });
                }
                Some(WidgetId::SidebarTab(id)) => {
                    let is_double = self.last_tab_click.is_some_and(|(t, last_id)| {
                        last_id == id
                            && now.saturating_duration_since(t)
                                < Duration::from_millis(MULTI_CLICK_MS)
                    });
                    if is_double {
                        self.last_tab_click = None;
                        self.sidebar_tab_drag = None;
                        self.start_rename_tab(id);
                        return true;
                    }
                    self.last_tab_click = Some((now, id));
                    if self.tabs.activate_id(id) {
                        self.on_active_tab_changed();
                    }
                    // Reordering a filtered list would be ambiguous.
                    if self.sidebar.filter.is_empty() {
                        let grab = self
                            .sidebar
                            .item_rects
                            .iter()
                            .find(|(t, _)| *t == id)
                            .map_or(0.0, |(_, r)| pos[1] - r.y);
                        self.sidebar_tab_drag = Some(SidebarTabDrag {
                            id,
                            start_y: pos[1],
                            active: false,
                            grab,
                            y: pos[1],
                        });
                    }
                }
                Some(WidgetId::FileRow(node)) => self.files_drag_start(node, pos),
                Some(WidgetId::EditorTab(pane, idx)) => {
                    self.editor_tab_press(pane, usize::from(idx), pos[0]);
                }
                Some(WidgetId::ProblemsResize) => {
                    self.editor_problems_resize_start(pos[1]);
                }
                Some(WidgetId::Api(widget)) => self.api_press(widget, pos),
                #[cfg(feature = "sql")]
                Some(WidgetId::Sql(widget)) => self.sql_press(widget, pos),
                Some(WidgetId::Project(hit)) => self.project_drag_start(hit),
                Some(WidgetId::ViewerText | WidgetId::ViewerTip(_) | WidgetId::ViewerImage) => {
                    self.api_focus_editor(pos);
                    #[cfg(feature = "sql")]
                    self.sql_focus_editor(pos);
                    self.viewer_press(pos);
                }
                Some(WidgetId::InputEditor) => {
                    if let Some(tab) = self.tabs.active_mut() {
                        let (line, col) = hit_test_line_col(&tab.editor_layout, pos[0], pos[1]);
                        let clicks = match self.editor_last_click {
                            Some((t, prev_pos, count))
                                if prev_pos == (line, col)
                                    && now.saturating_duration_since(t)
                                        < Duration::from_millis(MULTI_CLICK_MS) =>
                            {
                                count % 3 + 1
                            }
                            _ => 1,
                        };
                        self.editor_last_click = Some((now, (line, col), clicks));
                        let extend = Mods::from_winit(&self.modifiers).shift();
                        match clicks {
                            2 => tab.editor.select_word_at_line_col(line, col),
                            3 => tab.editor.select_line_at(line),
                            _ => tab.editor.set_cursor_at_line_col(line, col, extend),
                        }
                        self.editor_dragging = clicks == 1;
                    }
                }
                _ => {}
            }
            self.schedule_redraw();
            return true;
        }
        if self.mosaic_background_press(pos) {
            return true;
        }
        if self.in_chrome_bars(pos[0], pos[1]) {
            #[cfg(target_os = "macos")]
            if pos[1] < topbar::height_px(self.effective_ui_scale())
                && let Some(window) = &self.window
            {
                let _ = window.drag_window();
            }
            return true;
        }
        false
    }

    /// The left button goes up: ends a drag, or clicks a widget.
    fn left_release(&mut self, pos: [f32; 2], event_loop: &ActiveEventLoop) -> bool {
        self.color_pointer_up();
        self.api_release_drag();
        #[cfg(feature = "sql")]
        self.sql_release_drag();
        if self.mosaic_drag_end() {
            self.ui_state.pressed = None;
            self.schedule_redraw();
            return true;
        }
        if self.viewer_dragging {
            self.viewer_dragging = false;
            self.ui_state.pressed = None;
            self.markdown_release(pos);
            self.schedule_redraw();
            return true;
        }
        if self.files_inline_release() {
            self.ui_state.pressed = None;
            self.schedule_redraw();
            return true;
        }
        if self.scm_message_dragging {
            self.scm_message_dragging = false;
            self.ui_state.pressed = None;
            self.schedule_redraw();
            return true;
        }
        if self.editor_dragging {
            self.editor_dragging = false;
            self.ui_state.pressed = None;
            self.schedule_redraw();
            return true;
        }
        if self.browser_resizing || self.float_release() {
            self.browser_resizing = false;
            self.ui_state.pressed = None;
            if let Some(size) = self.window.as_ref().map(|w| w.inner_size()) {
                self.resize_session(size);
            }
            self.schedule_redraw();
            return true;
        }
        if self.scm_graph_drag.take().is_some() {
            self.ui_state.pressed = None;
            self.schedule_redraw();
            return true;
        }
        if self.panel_resizing.take().is_some() {
            self.ui_state.pressed = None;
            if let Some(size) = self.window.as_ref().map(|w| w.inner_size()) {
                self.resize_session(size);
            }
            self.sidebar_resize_pending = false;
            self.schedule_redraw();
            return true;
        }
        let was_dragging = self.tab_drag.take().is_some_and(|d| d.active)
            || self.sidebar_tab_drag.take().is_some_and(|d| d.active)
            || self.project_drag_finish(pos)
            || self.files_drag_finish()
            || self.editor_tab_drag_finish()
            || self.editor_problems_resize_finish();
        if self.ui_state.pressed.is_some() || was_dragging {
            if let Some(clicked) = self.ui_state.on_mouse_up(pos)
                && !was_dragging
            {
                self.widget_clicked(clicked, pos, event_loop);
            }
            self.schedule_redraw();
            return true;
        }
        self.in_chrome_bars(pos[0], pos[1]) && self.pointer.pressed.is_none()
    }

    /// A click on `clicked`.
    fn widget_clicked(&mut self, clicked: WidgetId, pos: [f32; 2], event_loop: &ActiveEventLoop) {
        match clicked {
            WidgetId::SshBar { tab, button } => {
                self.ssh_button(TabId(tab), button);
            }
            WidgetId::ToastClose(id) => {
                self.toasts.dismiss(id);
            }
            WidgetId::WindowButton(button) => {
                self.window_button(button, event_loop);
            }
            WidgetId::AppMenu => self.toggle_app_menu(),
            WidgetId::ToolsTab(tab)
                if self.solo_tools()
                    && matches!(
                        tab,
                        crate::ui::sidebar::ToolsTab::Browser
                            | crate::ui::sidebar::ToolsTab::Project
                    ) =>
            {
                // The browser stays in the main window: the
                // panel goes back there with it.
                self.tools_tab = tab;
                self.request_detach(detach_ui::DetachKind::Tools);
            }
            WidgetId::SessionsTab => {
                self.toggle_panel_open(SidebarSection::Sessions);
            }
            WidgetId::ToolsTab(tab) => {
                if tab == crate::ui::sidebar::ToolsTab::Browser && !self.browser_embedded() {
                    self.browser_button();
                } else {
                    self.open_tools(tab);
                }
            }
            WidgetId::Pane(id, part) => self.pane_click(id, part),
            WidgetId::Project(hit) => self.project_click(hit),
            WidgetId::SessionGroup(group) => self.focus_group(group),
            WidgetId::SessionGroupAdd(group) => {
                let profile = self.default_profile();
                self.spawn_in_group(profile, group);
            }
            WidgetId::NewGroup => self.open_new_group(),
            WidgetId::StatusForwards => self.open_forwards(),
            WidgetId::StatusCwd => {
                let anchor = self
                    .ui_state
                    .hit_test(pos[0], pos[1])
                    .map(|h| h.rect)
                    .unwrap_or_default();
                self.open_cwd_menu(anchor);
            }
            WidgetId::PanelClose(_) if self.solo_tools() => {
                self.request_detach(detach_ui::DetachKind::Tools);
            }
            WidgetId::PanelClose(section) => self.close_panel(section),
            WidgetId::SidebarSectionTab(section) => {
                self.select_sidebar_section(section);
            }
            WidgetId::FileRow(node) => self.files_click(node),
            WidgetId::FileHit(i) => self.files_hit_click(i as usize),
            WidgetId::ScmFile(id) => self.scm_file_click(id),
            WidgetId::ScmSectionHeader(section) => {
                self.scm_toggle_section(section);
            }
            WidgetId::ScmRefresh => self.scm_refresh(),
            WidgetId::ScmRowAction(row, action) => {
                self.scm_row_action(row, action);
            }
            WidgetId::ScmSectionAction(_, action) => {
                self.scm_section_action(action);
            }
            WidgetId::ToastAction(id) => self.toast_action(id),
            WidgetId::ScmCommit => self.scm_commit(false),
            WidgetId::ScmBranchChip => self.open_branch_picker(),
            WidgetId::ScmAiGenerate => self.ai_generate(),
            WidgetId::ScmSync | WidgetId::ScmSyncChanges => self.scm_sync_click(),
            WidgetId::ScmPublishRepo => self.scm_publish_repo(),
            WidgetId::ScmInit => self.scm_init(),
            WidgetId::ScmClone => self.scm_clone(),
            WidgetId::StatusScmCancel => self.scm_cancel(),
            WidgetId::ScmContinue => self.scm_continue(false),
            WidgetId::ScmGraphButton(button) => self.scm_graph_button(button),
            WidgetId::ScmGraphRow(index) => self.scm_graph_row_click(index),
            WidgetId::ScmGraphFile(commit, file) => {
                self.scm_graph_file_click(commit, file);
            }
            WidgetId::ScmStash(index) => self.scm_stash_click(index),
            WidgetId::ScmStashAction(index, action) => {
                self.scm_stash_action(index, action);
            }
            WidgetId::ScmStashFile(stash, file) => {
                self.scm_stash_file_click(stash, file);
            }
            WidgetId::ScmAbort => self.scm_continue(true),
            WidgetId::ScmCommitMenu | WidgetId::ScmMore => {
                self.open_scm_menu(clicked);
            }
            WidgetId::Search(widget) => self.project_search_click(widget),
            WidgetId::FilesRepoRoot => self.files_go_to_repo_root(),
            WidgetId::FilesHeaderAction(action) => self.files_header_action(action),
            WidgetId::FilesDocsLink => self.open_shell_integration_docs(),
            WidgetId::ViewerAction(action) => self.viewer_action(action),
            id @ (WidgetId::DetailRow(_) | WidgetId::DetailCopy(_) | WidgetId::DetailMap(_)) => {
                self.media_detail(id)
            }
            WidgetId::PdfThumb(page) => self.media_go_to(page),
            WidgetId::ProblemsFilter(filter) => {
                self.editor_set_problems_filter(filter);
            }
            WidgetId::ProblemsRow(idx) => {
                self.editor_problems_row_click(idx as usize);
            }
            WidgetId::EditorCompletionItem(idx) => {
                self.editor_accept_completion_at(usize::from(idx));
            }
            WidgetId::EditorFold(line) => self.editor_toggle_fold(line),
            WidgetId::EditorTabClose(pane, idx) => {
                self.editor_tab_close(pane, usize::from(idx));
            }
            WidgetId::DiffModeSelect(mode) => self.set_diff_mode(mode),
            WidgetId::DiffFold(row) => self.expand_diff_fold(row),
            WidgetId::DiffHunk(hunk, action) => self.scm_hunk_action(hunk, action),
            WidgetId::UpdateButton => self.ask_to_update(),
            WidgetId::Browser(part) => self.browser_click(part),
            WidgetId::Float(kind, part) => self.float_click(kind, part),
            WidgetId::FloatSearch => {
                self.prompt = Prompt::FloatSearch;
                self.schedule_redraw();
            }
            WidgetId::SidebarDetach => {
                self.request_detach(detach_ui::DetachKind::Tools);
            }
            WidgetId::TabClose(id) | WidgetId::SidebarTabClose(id) => {
                self.request_close_tab(id, event_loop)
            }
            WidgetId::SidebarWindow(id, file) => {
                self.show_session_window(id, usize::from(file));
            }
            WidgetId::SidebarWindowClose(id, file) => {
                self.close_session_window(id, usize::from(file), event_loop);
            }
            WidgetId::SidebarWindows(id) => {
                let folded = &mut self.sidebar.folded_windows;
                if !folded.remove(&id) {
                    folded.insert(id);
                }
                self.schedule_redraw();
            }
            WidgetId::PanelSearch(section) => {
                self.sidebar.section = section;
                self.prompt = Prompt::SidebarSearch;
                self.schedule_redraw();
            }
            // `+` always opens the menu of every terminal
            // (v0.16.0); `Ctrl+T` opens the default one.
            WidgetId::NewTab | WidgetId::NewTabMenu => {
                let anchor = self.ui_state.rect_of(clicked);
                self.open_profile_menu(anchor);
            }
            WidgetId::DirectCancel => {
                if let Some(session) = self.active_session() {
                    session.write(&[0x03]);
                }
            }
            WidgetId::ScrollToBottom => {
                self.perform(Action::ScrollBottom, event_loop);
            }
            WidgetId::BlockHeader(id) => {
                if let Some(tab) = self.tabs.active_mut() {
                    tab.blocks.select(Some(BlockId(id)));
                }
            }
            WidgetId::BlockToggleCollapse(id) => {
                if let Some(tab) = self.tabs.active_mut() {
                    tab.blocks.toggle_collapsed(BlockId(id));
                }
            }
            WidgetId::BlockCopyCmd(id) => {
                let cmd = self.tabs.active().and_then(|tab| {
                    let log = tab
                        .session
                        .command_log()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    log.records()
                        .iter()
                        .find(|r| r.id == id)
                        .and_then(|r| r.command.clone())
                });
                if let Some(cmd) = cmd {
                    self.clipboard.store(ClipboardKind::Clipboard, cmd);
                    self.copied_feedback = Some((WidgetId::BlockCopyCmd(id), Instant::now()));
                }
            }
            WidgetId::BlockCopyOut(id) => {
                let out_text = self.tabs.active().and_then(|tab| {
                    let log = tab
                        .session
                        .command_log()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let rec = log.records().iter().find(|r| r.id == id)?.clone();
                    let lth = log.lines_to_history();
                    drop(log);
                    let term = tab.session.term().lock();
                    let cur_abs = AbsLine(lth + term.grid().cursor.point.line.0.max(0) as u64);
                    Some(extract_record_output(&term, &rec, cur_abs, lth))
                });
                if let Some(text) = out_text {
                    self.clipboard.store(ClipboardKind::Clipboard, text);
                    self.copied_feedback = Some((WidgetId::BlockCopyOut(id), Instant::now()));
                }
            }
            WidgetId::BlockRerun(id) if self.rerun_restored(id) => {}
            WidgetId::BlockRerun(id) => {
                let mode = self.sync_active_input_mode();
                if mode == InputMode::DirectCommand {
                    self.push_toast(ToastKind::Info, "A command is already running".to_owned());
                } else {
                    let vh = self.block_viewport_rect().h;
                    if let Some(tab) = self.tabs.active_mut() {
                        let cmd = {
                            let log = tab
                                .session
                                .command_log()
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            log.records()
                                .iter()
                                .find(|r| r.id == id)
                                .and_then(|r| r.command.clone())
                        };
                        if let Some(cmd) = cmd {
                            let bracketed = tab.session.mode().contains(TermMode::BRACKETED_PASTE);
                            let shell = tab.profile.kind();
                            let mut bytes = format_for_pty(&cmd, bracketed, shell);
                            guard_after_resize(&mut bytes, shell, tab.session.take_resized());
                            tab.session.write(&bytes);
                            tab.blocks.scroll_to_bottom(vh);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// The viewer covers the grid; `Ctrl` opens a link.
    fn mouse_links(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed, button, ..
        } = *click;
        // The viewer covers the grid: nothing below it gets the click.
        if self.viewer_active() {
            return true;
        }
        // Ctrl+click (Cmd+click) on a link opens it; the click is not
        // reported to the app and does not select.
        if pressed
            && button == MouseButton::Left
            && let Some(link) = &self.hover_link
        {
            // A file of an SSH host is not on this machine (SPEC 36).
            if link.uri.starts_with("file:")
                && self.active_tab().is_some_and(|t| t.session.ssh().is_some())
            {
                return true;
            }
            // Local servers open in the built-in browser (SPEC 14).
            let uri = link.uri.clone();
            if self.browser_embedded() && crate::browser::local_port(&uri).is_some() {
                self.open_url_in_panel(uri);
            } else {
                open_link(&uri);
            }
            return true;
        }
        false
    }

    /// The terminal: reports to the program, selection, copy and paste.
    fn mouse_terminal(&mut self, click: &Click, _: &ActiveEventLoop) -> bool {
        let Click {
            pressed, button, ..
        } = *click;
        if pressed {
            self.pointer.pressed = Some(button);
            // A press goes to the app when it has the mouse; its release and
            // drag follow it, even if Shift changes meanwhile.
            self.pointer.press_reported = self.app_has_mouse();
        } else if self.pointer.pressed == Some(button) {
            self.pointer.pressed = None;
        }

        if self.pointer.press_reported {
            let action = if pressed {
                MouseAction::Press
            } else {
                self.pointer.press_reported = false;
                MouseAction::Release
            };
            self.pointer.last_reported = self.report_mouse(Some(button), action);
            return true;
        }

        match (button, pressed) {
            // Right click: with a selection, copies it and clears it;
            // without one, pastes.
            (MouseButton::Right, true) => {
                if !self.copy_selection(true) {
                    self.clipboard
                        .load(ClipboardKind::Clipboard, PasteTarget::Pty);
                }
            }
            // Linux: middle click pastes the PRIMARY selection.
            #[cfg(target_os = "linux")]
            (MouseButton::Middle, true) => {
                self.clipboard
                    .load(ClipboardKind::Primary, PasteTarget::Pty);
            }
            (MouseButton::Left, true) => self.start_selection(),
            (MouseButton::Left, false) => self.finish_selection(),
            _ => {}
        }
        false
    }

    /// Left release: on Linux the selection goes to PRIMARY; with
    /// `copy_on_select` a non-empty selection is also copied to the clipboard.
    fn finish_selection(&mut self) {
        #[cfg(target_os = "linux")]
        if let Some(text) = self.selection_text() {
            self.clipboard.store(ClipboardKind::Primary, text);
        }
        if self.settings.config.behavior.copy_on_select {
            self.copy_selection(false);
        }
    }

    /// Left press without mouse reporting: starts, or with Shift extends, a
    /// selection. Double click selects a word, triple click a line and
    /// Alt+drag a block.
    fn start_selection(&mut self) {
        let Some((point, side)) = self.pointer.cell else {
            return;
        };
        self.key_selection = None;
        let mods = Mods::from_winit(&self.modifiers);
        let clicks = self.pointer.clicks.click(Instant::now(), point);
        let Some(session) = self.active_session() else {
            return;
        };
        let mut term = session.term().lock();
        match &mut term.selection {
            // Shift+click extends the current selection to the clicked cell.
            Some(selection) if mods.shift() => selection.update(point, side),
            current => {
                let ty = match clicks {
                    2 => SelectionType::Semantic,
                    3 => SelectionType::Lines,
                    _ if mods.alt() => SelectionType::Block,
                    _ => SelectionType::Simple,
                };
                // A single click without drag leaves an empty selection:
                // nothing selected.
                *current = Some(Selection::new(ty, point, side));
            }
        }
        drop(term);
        self.schedule_redraw();
    }

    /// Mouse wheel: reported to the app when it has the mouse (one report
    /// per line); otherwise scrolls the scrollback, or sends arrow keys in
    /// the alternate screen when the app asked for `ALTERNATE_SCROLL`.
    fn handle_wheel(&mut self, delta: MouseScrollDelta) {
        let wheel = Wheel {
            delta,
            px: self.pointer.position.x as f32,
            py: self.pointer.position.y as f32,
            line: (40.0 * self.effective_ui_scale()).round(),
        };
        Self::run_stages(WHEEL_ORDER, |stage| stage(self, &wheel));
    }

    /// The settings screen.
    fn wheel_settings(&mut self, wheel: &Wheel) -> bool {
        let Wheel {
            delta,
            px,
            py,
            line,
        } = *wheel;
        if let Some(state) = &mut self.settings_ui
            && state.area.contains(px, py)
        {
            let rows = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y.signum() as isize * 3,
                MouseScrollDelta::PixelDelta(p) => {
                    -(p.y / f64::from(line.max(1.0))).round() as isize
                }
            };
            if state.page == SettingsPage::ConfigJson
                && let Some(json) = &mut state.json
                && json.layout.text_rect.contains(px, py)
            {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => -(y * 3.0).round() as isize,
                    MouseScrollDelta::PixelDelta(p) => {
                        -(p.y / f64::from(json.layout.line_h.max(1.0))).round() as isize
                    }
                };
                json.wheel(lines, Mods::from_winit(&self.modifiers).shift());
                self.schedule_redraw();
                return true;
            }
            if let Some(moved) = state.wheel_picker(rows, px, py) {
                if moved {
                    self.schedule_redraw();
                }
                return true;
            }
            let dy = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * line,
                MouseScrollDelta::PixelDelta(p) => -p.y as f32,
            };
            if state.nav_rect.contains(px, py) {
                if state.scroll_nav_by(dy) {
                    self.schedule_redraw();
                }
                return true;
            }
            if state.content_rect.contains(px, py) && state.scroll_by(dy) {
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The Stats view.
    fn wheel_stats(&mut self, wheel: &Wheel) -> bool {
        let Wheel {
            delta,
            px,
            py,
            line,
        } = *wheel;
        if let Prompt::Stats(state) = &mut self.prompt {
            let dy = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * line,
                MouseScrollDelta::PixelDelta(p) => -p.y as f32,
            };
            let moved = if state.nav_rect.contains(px, py) {
                state.scroll_nav_by(dy)
            } else {
                state.scroll_by(dy)
            };
            if moved {
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The menu of terminals.
    fn wheel_profile_menu(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, line, .. } = *wheel;
        if let Prompt::ProfileMenu(menu) = &mut self.prompt {
            let rows = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y.signum() as isize,
                MouseScrollDelta::PixelDelta(p) => {
                    -(p.y / f64::from(line.max(1.0))).round() as isize
                }
            };
            if menu.wheel(rows) {
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The palette.
    fn wheel_palette(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, px, py, .. } = *wheel;
        if let Prompt::Palette(palette) = &mut self.prompt {
            if palette.list_rect.contains(px, py) {
                let rows = match delta {
                    MouseScrollDelta::LineDelta(_, y) => {
                        if y > 0.0 {
                            -1
                        } else if y < 0.0 {
                            1
                        } else {
                            0
                        }
                    }
                    MouseScrollDelta::PixelDelta(p) => {
                        if p.y > 0.0 {
                            -1
                        } else if p.y < 0.0 {
                            1
                        } else {
                            0
                        }
                    }
                };
                if rows != 0 && palette.scroll_by(rows) {
                    self.schedule_redraw();
                }
            }
            return true;
        }
        false
    }

    /// A floating panel (SPEC 14) keeps the wheel.
    fn wheel_float(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, px, py, .. } = *wheel;
        // A floating panel (SPEC 14) keeps the wheel: its list scrolls,
        // nothing below it does.
        if self.over_float([px, py]) {
            let scale = self.effective_ui_scale();
            let shift_px = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * 36.0 * scale,
                MouseScrollDelta::PixelDelta(p) => -(p.y as f32),
            };
            let moved = if let Some(search) = &mut self.sidebar.files.search
                && search.list_rect.contains(px, py)
            {
                search.scroll_by(shift_px)
            } else if self.sidebar.files.list_rect.contains(px, py) {
                self.sidebar.files.scroll_by(shift_px)
            } else if self.sidebar.scm.list_rect.contains(px, py) {
                self.sidebar.scm.scroll_by(shift_px)
            } else {
                false
            };
            if moved {
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The Project tab and the API and SQL clients.
    fn wheel_clients(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, px, py, .. } = *wheel;
        if self.api.is_some() {
            let rows = match delta {
                MouseScrollDelta::LineDelta(_, y) => -(y * 3.0).round() as i32,
                MouseScrollDelta::PixelDelta(p) => -(p.y / 20.0).round() as i32,
            };
            if rows != 0 && self.project_wheel(rows, px, py) {
                return true;
            }
            if rows != 0 && self.api_wheel(rows, px, py) {
                return true;
            }
        }
        #[cfg(feature = "sql")]
        {
            let rows = match delta {
                MouseScrollDelta::LineDelta(_, y) => -(y * 3.0).round() as i32,
                MouseScrollDelta::PixelDelta(p) => -(p.y / 20.0).round() as i32,
            };
            if rows != 0 && self.sql_wheel(rows, px, py) {
                return true;
            }
        }
        false
    }

    /// The file viewer.
    fn wheel_viewer(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, px, py, .. } = *wheel;
        self.viewer_wheel(delta, px, py)
    }

    /// The tab strip, when its tabs overflow.
    fn wheel_tabs(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, px, py, .. } = *wheel;
        // Horizontal scroll over the tab strip when tabs overflow.
        if self.show_tabs() && self.tab_bar.strip_rect.contains(px, py) {
            let scale = self.effective_ui_scale();
            let shift_px = match delta {
                MouseScrollDelta::LineDelta(x, y) => {
                    let v = if x.abs() > y.abs() { -x } else { -y };
                    v * 40.0 * scale
                }
                MouseScrollDelta::PixelDelta(p) => {
                    let v = if p.x.abs() > p.y.abs() { -p.x } else { -p.y };
                    v as f32
                }
            };
            if self.tab_bar.scroll_by(shift_px) {
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The commit message box.
    fn wheel_commit_message(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, px, py, .. } = *wheel;
        if self.explorer_visible()
            && let Some(root) = self.changes.as_ref().map(|c| c.repo_root.clone())
            && let Some(draft) = self.sidebar.scm.drafts.get_mut(&root)
            && draft.box_rect.contains(px, py)
        {
            let delta_rows: isize = match delta {
                MouseScrollDelta::LineDelta(_, y) => {
                    let raw = (-y * 3.0).round() as isize;
                    if raw == 0 && y.abs() > 0.0 {
                        if y > 0.0 { -1 } else { 1 }
                    } else {
                        raw
                    }
                }
                MouseScrollDelta::PixelDelta(p) => {
                    let line_h = draft.line_h.max(1.0);
                    (-(p.y as f32) / line_h).round() as isize
                }
            };
            let scrolled = draft.scroll_by(delta_rows);
            let can_scroll = draft.can_scroll();
            if scrolled {
                self.schedule_redraw();
            }
            if can_scroll {
                return true;
            }
        }
        false
    }

    /// The commit graph and the list of changes.
    fn wheel_changes(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, px, py, .. } = *wheel;
        if self.sidebar.scm.graph.list_rect.contains(px, py) {
            let scale = self.effective_ui_scale();
            let shift_px = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * 36.0 * scale,
                MouseScrollDelta::PixelDelta(p) => -(p.y as f32),
            };
            if self.sidebar.scm.graph.scroll_by(shift_px) {
                self.scm_graph_more();
                self.schedule_redraw();
            }
            return true;
        }
        if self.sidebar.scm.list_rect.contains(px, py) {
            let scale = self.effective_ui_scale();
            let shift_px = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * 36.0 * scale,
                MouseScrollDelta::PixelDelta(p) => -(p.y as f32),
            };
            if self.sidebar.scm.scroll_by(shift_px) {
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The search results and the tree of Files.
    fn wheel_files(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, px, py, .. } = *wheel;
        if self
            .sidebar
            .files
            .search
            .as_ref()
            .is_some_and(|s| s.list_rect.contains(px, py))
        {
            let scale = self.effective_ui_scale();
            let shift_px = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * 36.0 * scale,
                MouseScrollDelta::PixelDelta(p) => -(p.y as f32),
            };
            if let Some(search) = &mut self.sidebar.files.search
                && search.scroll_by(shift_px)
            {
                self.schedule_redraw();
            }
            return true;
        }
        if self.sidebar.files.list_rect.contains(px, py) {
            let scale = self.effective_ui_scale();
            let shift_px = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * 36.0 * scale,
                MouseScrollDelta::PixelDelta(p) => -(p.y as f32),
            };
            if self.sidebar.files.scroll_by(shift_px) {
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The list of sessions.
    fn wheel_sessions(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, px, py, .. } = *wheel;
        if self.sidebar.list_rect.contains(px, py) {
            let scale = self.effective_ui_scale();
            let shift_px = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * 36.0 * scale,
                MouseScrollDelta::PixelDelta(p) => -(p.y as f32),
            };
            if self.sidebar.scroll_by(shift_px) {
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The input editor.
    fn wheel_input_editor(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, px, py, .. } = *wheel;
        if self.active_input_mode() == InputMode::Editor
            && self
                .tabs
                .active()
                .is_some_and(|t| t.editor_layout.text_rect.contains(px, py))
        {
            let delta_lines: isize = match delta {
                MouseScrollDelta::LineDelta(_, y) => {
                    if y > 0.0 {
                        -1
                    } else if y < 0.0 {
                        1
                    } else {
                        0
                    }
                }
                MouseScrollDelta::PixelDelta(p) => {
                    if p.y > 0.0 {
                        -1
                    } else if p.y < 0.0 {
                        1
                    } else {
                        0
                    }
                }
            };
            if delta_lines != 0
                && let Some(tab) = self.tabs.active_mut()
            {
                let max_vis = self.settings.config.editor.max_height_lines.max(1);
                let max_scroll = tab.editor.line_count().saturating_sub(max_vis);
                let next = (tab.editor.scroll_line() as isize + delta_lines)
                    .clamp(0, max_scroll as isize) as usize;
                tab.editor.set_scroll_line(next);
                self.schedule_redraw();
            }
            return true;
        }
        false
    }

    /// The blocks view.
    fn wheel_blocks(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, .. } = *wheel;
        if self.blocks_view_active() && !self.app_has_mouse() {
            let area = self.block_viewport_rect();
            let cell_h = self.renderer.as_ref().map_or(20.0, |r| r.cell().height);
            let delta_y = match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * cell_h * 3.0,
                MouseScrollDelta::PixelDelta(p) => -(p.y as f32),
            };
            if delta_y.abs() > 0.0 {
                let line_delta = matches!(delta, MouseScrollDelta::LineDelta(..));
                if self.settings.config.ui.smooth_scroll && line_delta {
                    let key = self.smooth_key();
                    if let (Some(key), Some(tab)) = (key, self.tabs.active_mut()) {
                        crate::smooth::wheel_blocks(
                            &mut tab.blocks,
                            &mut self.ui_state.anims,
                            key,
                            delta_y,
                            area.h,
                            Instant::now(),
                        );
                        self.schedule_redraw();
                    }
                } else {
                    // Touchpad pixels apply directly.
                    self.scroll_blocks_with(|blocks, vh| blocks.scroll_by(delta_y, vh));
                }
            }
            return true;
        }
        false
    }

    /// The terminal: reports to the program, or its scrollback.
    fn wheel_terminal(&mut self, wheel: &Wheel) -> bool {
        let Wheel { delta, .. } = *wheel;
        let Some(renderer) = &self.renderer else {
            return true;
        };
        let cell_height = renderer.cell().height;
        let lines = self.wheel.lines(delta, Instant::now(), cell_height);

        if self.app_has_mouse() {
            let vertical = if lines > 0 {
                MouseButton::WheelUp
            } else {
                MouseButton::WheelDown
            };
            for _ in 0..lines.unsigned_abs() {
                self.report_mouse(Some(vertical), MouseAction::Press);
            }
            // Horizontal wheel (tilt): one report per notch.
            if let MouseScrollDelta::LineDelta(x, _) = delta {
                // At least one report for a fractional notch.
                let notches = if x == 0.0 {
                    0
                } else {
                    (x.abs().round() as u32).max(1)
                };
                let horizontal = if x > 0.0 {
                    MouseButton::WheelRight
                } else {
                    MouseButton::WheelLeft
                };
                for _ in 0..notches {
                    self.report_mouse(Some(horizontal), MouseAction::Press);
                }
            }
            return true;
        }

        if lines == 0 {
            return true;
        }
        let Some(session) = self.active_session() else {
            return true;
        };
        let mode = session.mode();
        if mode.contains(TermMode::ALT_SCREEN) {
            if mode.contains(TermMode::ALTERNATE_SCROLL) {
                let app_cursor = mode.contains(TermMode::APP_CURSOR);
                session.write_remote(&alternate_scroll_bytes(lines, app_cursor));
            }
            return true;
        }
        if self.settings.config.ui.smooth_scroll && matches!(delta, MouseScrollDelta::LineDelta(..))
        {
            self.smooth_grid_scroll(lines);
        } else {
            self.scroll_viewport(Scroll::Delta(lines));
        }
        false
    }

    /// The shortcut of `event`. A `Ctrl+Alt` one that types a character is
    /// `AltGr` on that keyboard and no shortcut (SPEC 35).
    fn bound_action(&self, event: &KeyEvent) -> Option<Action> {
        let mods = Mods::from_winit(&self.modifiers);
        let base = event.key_without_modifiers();
        if crate::bindings::types_text(&event.logical_key, &base, mods) {
            return None;
        }
        self.settings.keymap.lookup(&base, mods)
    }

    /// The selected text, if anything is selected.
    fn selection_text(&self) -> Option<String> {
        let session = self.active_session()?;
        let term = session.term().lock();
        term.selection_to_string().filter(|text| !text.is_empty())
    }

    /// Copies the selected text to the clipboard; `clear` also removes the
    /// selection. Returns whether there was a selection to copy.
    fn copy_selection(&mut self, clear: bool) -> bool {
        let Some(session) = self.active_session() else {
            return false;
        };
        let mut term = session.term().lock();
        let Some(text) = term.selection_to_string().filter(|text| !text.is_empty()) else {
            return false;
        };
        if clear {
            term.selection = None;
        }
        drop(term);
        self.clipboard.store(ClipboardKind::Clipboard, text);
        if clear {
            self.schedule_redraw();
        }
        true
    }

    /// A `select_*` shortcut. The input editor has its own selection, and an
    /// open file takes no key of the terminal.
    fn extend_selection(&mut self, how: SelectStep) -> bool {
        if self.viewer_active() || self.keyboard_to_app() {
            return true;
        }
        if self.active_input_mode() == InputMode::Editor {
            return false;
        }
        let blocks = self.blocks_view_active();
        let Some(tab) = self.tabs.active() else {
            return true;
        };
        let mut term = tab.session.term().lock();
        let selected = KeySelection::extend(self.key_selection, tab.id, &mut term, how);
        let scroll = selected.scroll_to_show(&term);
        drop(term);
        self.key_selection = Some(selected);
        if scroll != 0 && !blocks {
            self.scroll_viewport(Scroll::Delta(scroll));
        }
        self.schedule_redraw();
        true
    }

    /// Pastes `text`, first asking in the overlay row when it has several
    /// lines and the app has no bracketed paste (each line would run).
    fn request_paste(&mut self, text: String) {
        let Some(session) = self.active_session() else {
            return;
        };
        let bracketed = session.mode().contains(TermMode::BRACKETED_PASTE);
        let lines = line_count(&text);
        if self.settings.config.behavior.paste_warn_multiline && !bracketed && lines > 1 {
            self.prompt = Prompt::PasteConfirm(text);
            self.show_bar(Some(OverlayBar {
                text: format!("Paste {lines} lines? Enter: paste · Esc: cancel"),
                style: BarStyle::Normal,
            }));
            return;
        }
        self.paste(&text);
    }

    /// Shows or hides the overlay row.
    fn show_bar(&mut self, bar: Option<OverlayBar>) {
        if let Some(renderer) = &mut self.renderer {
            renderer.set_bar(bar);
        }
        self.schedule_redraw();
    }

    /// Keys while a prompt owns the keyboard: nothing reaches the PTY.
    fn prompt_key(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) {
        if event.state != ElementState::Pressed {
            return;
        }
        if matches!(self.prompt, Prompt::Search) {
            self.search_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::RenameTab { .. }) {
            self.rename_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::SidebarSearch | Prompt::FloatSearch) {
            self.sidebar_search_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::BrowserUrl) {
            self.browser_url_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::ApiTree) {
            self.api_tree_key(event);
            if let Some(action) = self.api_pending_action.take() {
                self.perform(action, event_loop);
            }
            return;
        }
        #[cfg(feature = "sql")]
        if matches!(self.prompt, Prompt::SqlTree) {
            self.sql_tree_key(event);
            return;
        }
        #[cfg(feature = "sql")]
        if matches!(self.prompt, Prompt::SqlMenu(_)) {
            self.sql_menu_key(event);
            return;
        }
        #[cfg(feature = "sql")]
        if matches!(self.prompt, Prompt::SqlPassword(_)) {
            self.sql_password_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::ApiMenu(_)) {
            self.api_menu_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::ApiDialog(_)) {
            self.api_dialog_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::ProjectSearch) {
            self.project_search_key(event, event_loop);
            return;
        }
        if matches!(self.prompt, Prompt::FilesTree) {
            self.files_tree_key(event, event_loop);
            return;
        }
        if matches!(self.prompt, Prompt::FilesInlineEdit) {
            self.files_inline_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::ScmList) {
            self.scm_list_key(event, event_loop);
            return;
        }
        if matches!(self.prompt, Prompt::ScmMessage) {
            self.scm_message_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::BranchPicker(_)) {
            self.branch_picker_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::Palette(_)) {
            self.palette_key(event, event_loop);
            return;
        }
        if matches!(self.prompt, Prompt::HistorySearch(_)) {
            self.history_search_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::Stats(_)) {
            self.stats_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::Welcome(_)) {
            if matches!(
                event.logical_key,
                Key::Named(NamedKey::Escape | NamedKey::Enter)
            ) {
                self.dismiss_welcome();
            }
            return;
        }
        if matches!(self.prompt, Prompt::ContextMenu(_)) {
            self.context_menu_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::Forwards(_)) {
            if event.logical_key == Key::Named(NamedKey::Escape) {
                self.prompt = Prompt::None;
                self.schedule_redraw();
            }
            return;
        }
        if matches!(self.prompt, Prompt::BrowserMenu(_)) {
            self.browser_menu_key(event);
            return;
        }
        if matches!(self.prompt, Prompt::ProfileMenu(_)) {
            match &event.logical_key {
                Key::Named(NamedKey::ArrowUp) => {
                    if let Prompt::ProfileMenu(menu) = &mut self.prompt {
                        menu.move_up();
                        self.schedule_redraw();
                    }
                }
                Key::Named(NamedKey::ArrowDown) => {
                    if let Prompt::ProfileMenu(menu) = &mut self.prompt {
                        menu.move_down();
                        self.schedule_redraw();
                    }
                }
                Key::Named(NamedKey::Enter) => {
                    if let Prompt::ProfileMenu(menu) =
                        std::mem::replace(&mut self.prompt, Prompt::None)
                    {
                        let selected = menu.selected;
                        self.pick_profile(menu, selected);
                    }
                    self.schedule_redraw();
                }
                Key::Named(NamedKey::Escape) => {
                    self.prompt = Prompt::None;
                    self.schedule_redraw();
                }
                _ => {}
            }
            return;
        }
        match &event.logical_key {
            Key::Named(NamedKey::Enter) => {
                if let Prompt::PasteConfirm(text) =
                    std::mem::replace(&mut self.prompt, Prompt::None)
                {
                    self.show_bar(None);
                    self.paste(&text);
                }
            }
            Key::Named(NamedKey::Escape) => {
                self.prompt = Prompt::None;
                self.show_bar(None);
            }
            _ => {}
        }
    }

    /// Opens the `Ctrl+R` search with the editor text as its query.
    fn open_history_search(&mut self) {
        let Some(tab) = self.tabs.active() else {
            return;
        };
        self.completion = None;
        let state = HistorySearchState::new(
            tab.id,
            tab.editor.text().to_owned(),
            self.suggest.history(),
            unix_secs(std::time::SystemTime::now()),
        );
        self.prompt = Prompt::HistorySearch(Box::new(state));
        self.schedule_redraw();
    }

    /// Keys of the `Ctrl+R` search: `↑`/`↓` (and `Ctrl+R`) move, `Enter`
    /// inserts the command in the editor without running it, `Esc` closes
    /// and restores the draft, the rest edits the query.
    fn history_search_key(&mut self, event: &KeyEvent) {
        let mods = Mods::from_winit(&self.modifiers);
        let now = unix_secs(std::time::SystemTime::now());
        let Prompt::HistorySearch(state) = &mut self.prompt else {
            return;
        };
        let history = self.suggest.history();
        match &event.logical_key {
            Key::Named(NamedKey::ArrowDown) => state.next(),
            Key::Named(NamedKey::ArrowUp) => state.prev(),
            Key::Named(NamedKey::Backspace) => state.backspace(Reach::of(mods), history, now),
            Key::Named(NamedKey::Enter) => {
                let command = state.selected_command(history).map(str::to_owned);
                let tab_id = state.tab;
                self.prompt = Prompt::None;
                if let Some(command) = command {
                    self.set_editor_text(tab_id, &command);
                }
            }
            Key::Named(NamedKey::Escape) => {
                let (tab_id, draft) = (state.tab, state.draft.clone());
                self.prompt = Prompt::None;
                self.set_editor_text(tab_id, &draft);
            }
            _ => {
                let base = event.key_without_modifiers();
                if mods.ctrl()
                    && !mods.alt()
                    && matches!(&base, Key::Character(c) if c.eq_ignore_ascii_case("r"))
                {
                    state.next();
                } else if let Some(text) = event
                    .text
                    .as_deref()
                    .filter(|t| !t.is_empty() && !t.chars().any(char::is_control))
                    && (!mods.ctrl() || mods.alt())
                    && !mods.super_key()
                {
                    state.push_str(text, history, now);
                }
            }
        }
        self.schedule_redraw();
    }

    /// Replaces the whole text of `tab_id`'s editor (cursor at the end),
    /// without running it.
    fn set_editor_text(&mut self, tab_id: TabId, text: &str) {
        if let Some(tab) = self.tabs.get_mut(tab_id) {
            let len = tab.editor.text().len();
            tab.editor.replace_range(0..len, text);
        }
        self.schedule_redraw();
    }

    /// Keys of the statistics panel: `Esc` closes, arrows and page keys
    /// scroll.
    fn stats_key(&mut self, event: &KeyEvent) {
        let line = (40.0 * self.effective_ui_scale()).round();
        let shift = self.modifiers.state().shift_key();
        let Prompt::Stats(state) = &mut self.prompt else {
            return;
        };
        let page = (state.modal_rect.h * 0.8).max(line);
        let moved = match &event.logical_key {
            Key::Named(NamedKey::Escape) => {
                self.prompt = Prompt::None;
                true
            }
            Key::Named(NamedKey::ArrowDown) => state.scroll_by(line),
            Key::Named(NamedKey::ArrowUp) => state.scroll_by(-line),
            Key::Named(NamedKey::PageDown) => state.scroll_by(page),
            Key::Named(NamedKey::PageUp) => state.scroll_by(-page),
            Key::Named(NamedKey::Home) => state.scroll_by(-state.max_scroll),
            Key::Named(NamedKey::End) => state.scroll_by(state.max_scroll),
            // Tab and Shift+Tab move between the sections, ← and → between
            // the tabs of AI.
            Key::Named(NamedKey::Tab) => {
                state.step_page(if shift { -1 } else { 1 });
                true
            }
            Key::Named(NamedKey::ArrowLeft) => state.step_tab(-1),
            Key::Named(NamedKey::ArrowRight) => state.step_tab(1),
            _ => false,
        };
        if moved {
            self.schedule_redraw();
        }
    }

    /// Keys in the sidebar's search field: text filters the sessions,
    /// `Enter` opens the first match, `Esc` clears the field and leaves it.
    fn sidebar_search_key(&mut self, event: &KeyEvent) {
        let section = self.search_section();
        let mods = Mods::from_winit(&self.modifiers);
        let base = event.key_without_modifiers();
        match &event.logical_key {
            Key::Named(NamedKey::Enter) if section == SidebarSection::Files => {
                // The selected (or first) result opens.
                if let Some(i) = self.sidebar.files.hit_cursor {
                    self.files_hit_click(i);
                }
            }
            Key::Named(NamedKey::ArrowDown) if section == SidebarSection::Files => {
                // `↓` moves the keyboard to the tree or the results.
                self.prompt = Prompt::FilesTree;
                self.schedule_redraw();
            }
            Key::Named(NamedKey::Enter | NamedKey::ArrowDown)
                if section == SidebarSection::Changes =>
            {
                // The keyboard moves to the Source Control list.
                self.prompt = Prompt::ScmList;
                self.schedule_redraw();
            }
            Key::Named(NamedKey::Enter) => {
                let home = self.home_dir.clone();
                let first = self
                    .tabs
                    .tabs()
                    .iter()
                    .filter(|t| !t.is_viewer())
                    .find(|t| {
                        let title = t.display_title(home.as_deref());
                        let cwd = t
                            .cwd
                            .as_deref()
                            .map(|p| statusbar::abbreviate_cwd(p, home.as_deref(), 28));
                        self.sidebar.matches(
                            &title,
                            cwd.as_deref(),
                            t.git_status.as_ref().map(|g| g.branch.as_str()),
                        )
                    })
                    .map(|t| t.id);
                self.sidebar.filter.clear();
                self.prompt = Prompt::None;
                if let Some(id) = first
                    && self.tabs.activate_id(id)
                {
                    self.on_active_tab_changed();
                }
                self.schedule_redraw();
            }
            Key::Named(NamedKey::Escape) => {
                self.sidebar.filter_mut_for(section).clear();
                self.prompt = Prompt::None;
                self.files_filter_changed();
                self.schedule_redraw();
            }
            Key::Named(NamedKey::Backspace) => {
                Reach::of(mods).pop(self.sidebar.filter_mut_for(section));
                self.files_filter_changed();
                self.schedule_redraw();
            }
            _ if matches!(
                self.settings.keymap.lookup(&base, mods),
                Some(Action::Paste | Action::PasteOrLiteral)
            ) =>
            {
                self.clipboard
                    .load(ClipboardKind::Clipboard, PasteTarget::SearchQuery);
            }
            _ => {
                let input = event
                    .text
                    .as_deref()
                    .filter(|t| !t.is_empty() && !t.chars().any(char::is_control));
                if let Some(s) = input
                    && (!mods.ctrl() || mods.alt())
                {
                    self.sidebar.filter_mut_for(section).push_str(s);
                    self.files_filter_changed();
                    self.schedule_redraw();
                }
            }
        }
    }

    /// The section the focused search field filters (SPEC 14): the
    /// floating explorer's, or Sessions in the sidebar while Files and
    /// Changes float.
    fn search_section(&self) -> SidebarSection {
        match self.prompt {
            Prompt::FloatSearch => self.sidebar.section,
            _ if self.explorer_mode == crate::ui::float::PanelMode::Floating => {
                SidebarSection::Sessions
            }
            _ => self.sidebar.section,
        }
    }

    /// Keys while renaming a tab inline (`Enter` commits, `Esc` cancels,
    /// empty string restores automatic title).
    fn rename_key(&mut self, event: &KeyEvent) {
        let mods = Mods::from_winit(&self.modifiers);
        let base = event.key_without_modifiers();
        match &event.logical_key {
            Key::Named(NamedKey::Enter) => self.commit_rename_tab(),
            Key::Named(NamedKey::Escape) => {
                self.prompt = Prompt::None;
                self.schedule_redraw();
            }
            Key::Named(NamedKey::Backspace) => {
                if let Prompt::RenameTab { text, .. } = &mut self.prompt {
                    Reach::of(mods).pop(text);
                    self.schedule_redraw();
                }
            }
            _ if matches!(
                self.settings.keymap.lookup(&base, mods),
                Some(Action::Paste | Action::PasteOrLiteral)
            ) =>
            {
                self.clipboard
                    .load(ClipboardKind::Clipboard, PasteTarget::SearchQuery);
            }
            _ => {
                let input = event
                    .text
                    .as_deref()
                    .filter(|t| !t.is_empty() && !t.chars().any(char::is_control));
                if let Some(s) = input
                    && (!mods.ctrl() || mods.alt())
                    && let Prompt::RenameTab { text, .. } = &mut self.prompt
                {
                    text.push_str(s);
                    self.schedule_redraw();
                }
            }
        }
    }

    /// Keys in the search bar: text edits the query (searched again from
    /// the bottom), Enter/Shift+Enter go to the older/newer match, Alt+C and
    /// Alt+R toggle case and regex, paste appends the clipboard's first
    /// line, Esc closes the bar and leaves the viewport where it is.
    fn search_key(&mut self, event: &KeyEvent) {
        let mods = Mods::from_winit(&self.modifiers);
        if !matches!(self.prompt, Prompt::Search) {
            return;
        }
        // Alt+C / Alt+R by the unmodified key: on macOS Option composes
        // another character.
        let base = event.key_without_modifiers();
        let alt_toggle = |c: &str| {
            mods.alt()
                && !mods.ctrl()
                && matches!(&base, Key::Character(k) if k.eq_ignore_ascii_case(c))
        };
        let is_paste = matches!(
            self.settings.keymap.lookup(&base, mods),
            Some(Action::Paste | Action::PasteOrLiteral)
        );
        if matches!(&event.logical_key, Key::Named(NamedKey::Escape)) {
            self.prompt = Prompt::None;
            self.show_bar(None);
            return;
        }
        if is_paste {
            self.clipboard
                .load(ClipboardKind::Clipboard, PasteTarget::SearchQuery);
            return;
        }
        let Some(tab) = self.tabs.active_mut() else {
            return;
        };
        let state = &mut tab.search;
        let step = match &event.logical_key {
            Key::Named(NamedKey::Enter) if mods.shift() => SearchStep::Newer,
            Key::Named(NamedKey::Enter) => SearchStep::Older,
            Key::Named(NamedKey::Backspace) => {
                Reach::of(mods).pop(&mut state.query);
                SearchStep::Query
            }
            _ if alt_toggle("c") => {
                state.case_sensitive = !state.case_sensitive;
                SearchStep::Query
            }
            _ if alt_toggle("r") => {
                state.regex = !state.regex;
                SearchStep::Query
            }
            _ => {
                // Text, but not Ctrl+key (AltGr text is fine).
                let text = event
                    .text
                    .as_deref()
                    .filter(|t| !t.is_empty() && !t.chars().any(char::is_control));
                match text {
                    Some(text) if !mods.ctrl() || mods.alt() => {
                        state.query.push_str(text);
                        SearchStep::Query
                    }
                    _ => return,
                }
            }
        };
        self.run_search(step);
    }

    /// Searches after a query change or moves to the next match, scrolls
    /// the match into view and refreshes the bar.
    fn run_search(&mut self, step: SearchStep) {
        if !matches!(self.prompt, Prompt::Search) {
            return;
        }
        let Some(tab) = self.tabs.active_mut() else {
            return;
        };
        let term = tab.session.term().lock();
        match step {
            SearchStep::Query => tab.search.update(&term),
            SearchStep::Older => tab.search.next_older(&term),
            SearchStep::Newer => tab.search.next_newer(&term),
        }
        // The last row is under the bar.
        let visible_rows = term.screen_lines().saturating_sub(1);
        let delta = tab.search.current.as_ref().map_or(0, |m| {
            scroll_delta(m, term.grid().display_offset(), visible_rows)
        });
        let bar = search_bar(&tab.search);
        let current_match_line = tab.search.current.as_ref().map(|m| m.start().line.0);
        drop(term);
        if self.blocks_view_active() {
            if let Some(match_line) = current_match_line {
                let area = self.block_viewport_rect();
                let ui_scale = self.effective_ui_scale();
                let cell_h = self.renderer.as_ref().map_or(20.0, |r| r.cell().height);
                let metrics = BlockMetrics::scaled(cell_h, ui_scale);
                if let Some(tab) = self.tabs.active_mut() {
                    let lines_to_history = tab
                        .session
                        .command_log()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .lines_to_history();
                    let target_abs =
                        AbsLine((lines_to_history as i64 + i64::from(match_line)).max(0) as u64);
                    if let Some(entry) = tab.blocks.entries.iter().find(|e| {
                        e.first_visible_line.is_some_and(|first| {
                            target_abs.0 >= first.0
                                && target_abs.0 < first.0.saturating_add(e.visible_line_count)
                        })
                    }) {
                        let first = entry.first_visible_line.unwrap_or(target_abs);
                        let row_y = entry.output_y_start(metrics)
                            + (target_abs.0 - first.0) as f32 * metrics.cell_height_px;
                        tab.blocks.scroll_y = (row_y - area.h * 0.5).max(0.0);
                        tab.blocks.pinned_to_bottom = false;
                        tab.blocks.clamp_scroll(area.h);
                    }
                }
            }
        } else if delta != 0 {
            self.scroll_viewport(Scroll::Delta(delta));
        }
        self.show_bar(Some(bar));
    }

    /// Writes pasted text to the PTY (bracketed if the app asked for it),
    /// returns to the bottom and clears the selection.
    fn paste(&mut self, text: &str) {
        let Some(session) = self.active_session() else {
            return;
        };
        let bracketed = session.mode().contains(TermMode::BRACKETED_PASTE);
        let bytes = paste_bytes(text, bracketed);
        if bytes.len() > PASTE_THREAD_BYTES {
            session.write_in_background(bytes);
        } else {
            session.write(&bytes);
        }
        if session.term().lock().selection.take().is_some() {
            self.schedule_redraw();
        }
        self.scroll_viewport(Scroll::Bottom);
    }

    /// What has the keyboard, for [`takes_shortcut`].
    fn shortcut_focus(&self) -> ShortcutFocus {
        ShortcutFocus {
            tab: self.tabs.active().is_some(),
            editor: self.active_input_mode() == InputMode::Editor,
            blocks: self.blocks_view_active(),
            alt_screen: self
                .active_session()
                .is_some_and(|s| s.mode().contains(TermMode::ALT_SCREEN)),
            endpoint: self.api_active().is_some(),
        }
    }

    /// Runs a shortcut. Returns `false` when the key should go to the PTY
    /// after all.
    fn perform(&mut self, action: Action, event_loop: &ActiveEventLoop) -> bool {
        if !takes_shortcut(action, &self.shortcut_focus()) {
            return false;
        }
        match action {
            // Ctrl+C copies and clears a selection; without one it is ^C (or clears editor).
            Action::CopyOrInterrupt => {
                if self.active_input_mode() == InputMode::Editor {
                    if let Some(text) = self.tabs.active().and_then(|t| t.editor.copy()) {
                        self.clipboard.store(ClipboardKind::Clipboard, text);
                        if let Some(tab) = self.tabs.active_mut() {
                            tab.editor.clear_selection();
                        }
                        self.schedule_redraw();
                        return true;
                    }
                    if self.copy_selection(true) {
                        return true;
                    }
                    if let Some(tab) = self.tabs.active_mut()
                        && !tab.editor.is_empty()
                    {
                        tab.editor.clear();
                        self.schedule_redraw();
                        return true;
                    }
                }
                self.copy_selection(true)
            }
            Action::Copy => {
                if self.active_input_mode() == InputMode::Editor
                    && let Some(text) = self.tabs.active().and_then(|t| t.editor.copy())
                {
                    self.clipboard.store(ClipboardKind::Clipboard, text);
                    return true;
                }
                self.copy_selection(false);
                true
            }
            Action::ScrollPageUp
            | Action::ScrollPageDown
            | Action::ScrollTop
            | Action::ScrollBottom => {
                if self.blocks_view_active() {
                    self.scroll_blocks_with(|blocks, vh| match action {
                        Action::ScrollPageUp => blocks.scroll_by(-vh * 0.85, vh),
                        Action::ScrollPageDown => blocks.scroll_by(vh * 0.85, vh),
                        Action::ScrollTop => blocks.scroll_to_top(),
                        _ => blocks.scroll_to_bottom(vh),
                    });
                    return true;
                }
                let Some(session) = self.active_session() else {
                    return true;
                };
                if self.settings.config.ui.smooth_scroll {
                    let (rows, history) = {
                        let term = session.term().lock();
                        (
                            term.screen_lines() as i32,
                            i32::try_from(term.grid().history_size()).unwrap_or(i32::MAX),
                        )
                    };
                    self.smooth_grid_scroll(scroll_lines(action, rows, history));
                    return true;
                }
                let scroll = match action {
                    Action::ScrollPageUp => Scroll::PageUp,
                    Action::ScrollPageDown => Scroll::PageDown,
                    Action::ScrollTop => Scroll::Top,
                    _ => Scroll::Bottom,
                };
                self.scroll_viewport(scroll);
                true
            }
            Action::Paste => {
                let target = if self.active_input_mode() == InputMode::Editor {
                    PasteTarget::InputEditor
                } else {
                    PasteTarget::Pty
                };
                self.clipboard.load(ClipboardKind::Clipboard, target);
                true
            }
            Action::PasteOrLiteral => {
                let target = if self.active_input_mode() == InputMode::Editor {
                    PasteTarget::InputEditor
                } else {
                    PasteTarget::PtyOrLiteral
                };
                self.clipboard.load(ClipboardKind::Clipboard, target);
                true
            }
            Action::SelectWordLeft
            | Action::SelectWordRight
            | Action::SelectRowUp
            | Action::SelectRowDown
            | Action::SelectRowStart
            | Action::SelectRowEnd
            | Action::SelectScreenTop
            | Action::SelectScreenBottom => action
                .extends()
                .is_none_or(|how| self.extend_selection(how)),
            Action::OpenSearch => {
                let Some(tab) = self.tabs.active_mut() else {
                    return true;
                };
                tab.search = SearchState::default();
                let bar = search_bar(&tab.search);
                self.prompt = Prompt::Search;
                self.show_bar(Some(bar));
                true
            }
            Action::NewTab => {
                let profile = self.default_profile();
                self.spawn_tab(profile);
                true
            }
            Action::CloseTab => {
                // The app focused: the last opened window; else the focused.
                let target = if self.mosaic.app_focus {
                    self.last_opened_pane()
                } else {
                    self.tabs.active_id()
                };
                if let Some(id) = target {
                    self.request_close_tab(id, event_loop);
                }
                true
            }
            Action::ReopenClosedTab => {
                self.reopen_closed_tab();
                true
            }
            Action::NewGroup => {
                self.open_new_group();
                true
            }
            Action::ToggleMaximizePane => {
                if self.solo.is_none()
                    && let Some(id) = self.tabs.active_id()
                {
                    self.toggle_maximize(id);
                }
                true
            }
            Action::TogglePanel => {
                self.toggle_tools_panel();
                true
            }
            Action::NextTab => {
                if self.tabs.next_tab() {
                    self.on_active_tab_changed();
                }
                true
            }
            Action::PrevTab => {
                if self.tabs.prev_tab() {
                    self.on_active_tab_changed();
                }
                true
            }
            Action::SelectTab1
            | Action::SelectTab2
            | Action::SelectTab3
            | Action::SelectTab4
            | Action::SelectTab5
            | Action::SelectTab6
            | Action::SelectTab7
            | Action::SelectTab8
            | Action::SelectTab9 => {
                if let Some(slot) = action.select_tab_index()
                    && self.tabs.select_shortcut_slot(slot)
                {
                    self.on_active_tab_changed();
                }
                true
            }
            Action::OpenSettings => {
                self.open_settings(SettingsPage::Appearance);
                true
            }
            Action::FindInProject => {
                self.find_in_project();
                true
            }
            Action::SplitRight => {
                self.split_window(crate::ui::split::SplitAxis::Horizontal);
                true
            }
            Action::SplitDown => {
                self.split_window(crate::ui::split::SplitAxis::Vertical);
                true
            }
            Action::ResetLayout => {
                self.reset_layout();
                true
            }
            Action::ToggleFiles => {
                self.toggle_files();
                true
            }
            Action::OpenChanges => {
                self.open_changes();
                true
            }
            Action::GitCommit
            | Action::GitCheckout
            | Action::GitSync
            | Action::GitFetch
            | Action::GitGenerateMessage
            | Action::GitOutput => {
                self.git_action(action);
                true
            }
            Action::EditorSave => {
                self.editor_save_active();
                true
            }
            Action::EditorSaveAll => {
                self.editor_save_all();
                true
            }
            Action::EditorCloseTab => {
                self.editor_close_active_tab();
                true
            }
            Action::EditorFindReplace => {
                self.open_viewer_replace();
                true
            }
            Action::EditorToggleComment => {
                self.editor_toggle_comment();
                true
            }
            Action::EditorFold => {
                self.editor_fold();
                true
            }
            Action::EditorUnfold => {
                self.editor_unfold();
                true
            }
            Action::EditorWordWrap => {
                self.editor_toggle_word_wrap();
                true
            }
            Action::EditorFoldAll => {
                self.editor_fold_all();
                true
            }
            Action::EditorUnfoldAll => {
                self.editor_unfold_all();
                true
            }
            // With an image focused its own keys handle them; from the
            // palette they do the same.
            Action::ViewerZoomFit => self.media_zoom(crate::ui::viewer::media::Zoom::Fit),
            Action::ViewerZoomActual => {
                self.media_zoom(crate::ui::viewer::media::Zoom::Factor(1.0))
            }
            Action::ViewerTogglePreview => {
                self.env_toggle_values()
                    || self.media_toggle_source()
                    || self.markdown_toggle_preview()
                    || self.html_toggle_preview()
            }
            Action::ViewerToggleDetails => self.media_toggle_details(),
            Action::EditorNextProblem => {
                self.editor_jump_problem(true);
                true
            }
            Action::EditorPrevProblem => {
                self.editor_jump_problem(false);
                true
            }
            Action::EditorToggleProblems => {
                self.editor_toggle_problems();
                true
            }
            Action::EditorRunLinter => {
                self.editor_run_linter();
                true
            }
            Action::EditorFormat => {
                self.editor_format_active();
                true
            }
            Action::EditorEditColor => {
                self.editor_edit_color();
                true
            }
            Action::EditorTriggerCompletion => {
                self.editor_refresh_completion(false);
                true
            }
            Action::FilesNewFile => {
                self.files_palette_new_entry(false);
                true
            }
            Action::FilesNewFolder => {
                self.files_palette_new_entry(true);
                true
            }
            Action::ClearSavedSession => {
                self.clear_saved_session();
                true
            }
            Action::RemoteStop => {
                if self.settings.config.remote.enabled {
                    self.set_remote_enabled(false);
                }
                true
            }
            Action::OpenInEditor => {
                match self.viewer_editor_request() {
                    Some(request) => self.open_in_editor(request),
                    None => self.open_cwd_in_editor(),
                }
                true
            }
            Action::ApiSend => {
                if let Some(tab) = self.api_active() {
                    self.api_send(tab);
                }
                true
            }
            Action::SqlRun | Action::SqlRunAll | Action::ToggleSqlPanel => {
                #[cfg(feature = "sql")]
                self.sql_perform(action);
                true
            }
            Action::ToggleApiPanel => {
                if self.tools_visible() && self.tools_tab == crate::ui::sidebar::ToolsTab::Api {
                    self.close_panel(SidebarSection::Files);
                } else {
                    self.api_open_panel();
                }
                true
            }
            Action::OpenBrowser => {
                self.toggle_browser_panel();
                true
            }
            Action::RenameTab => {
                if let Some(id) = self.tabs.active_id() {
                    self.start_rename_tab(id);
                }
                true
            }
            Action::ToggleSidebar => {
                self.toggle_sidebar();
                true
            }
            Action::ZoomIn => {
                self.zoom(1.0);
                true
            }
            Action::ZoomOut => {
                self.zoom(-1.0);
                true
            }
            Action::ZoomReset => {
                self.zoom(-self.font_zoom);
                true
            }
            Action::ClearScreen => {
                if let Some(tab) = self.tabs.active_mut() {
                    tab.blocks.clear_view();
                    self.schedule_redraw();
                }
                true
            }
            Action::ClearBlocks => {
                let Some(tab) = self.tabs.active_mut() else {
                    return true;
                };
                let last = tab
                    .session
                    .command_log()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .records()
                    .back()
                    .map_or(0, |r| r.id);
                tab.blocks.clear_all(last);
                self.schedule_redraw();
                true
            }
            Action::NewTabWithProfile => {
                let anchor = self.ui_state.rect_of(WidgetId::NewTabMenu);
                self.open_profile_menu(anchor);
                true
            }
            Action::AppMenu => {
                self.toggle_app_menu();
                true
            }
            Action::OpenPalette => {
                self.open_palette(PaletteMode::Actions);
                true
            }
            Action::ToggleProjectPanel => {
                self.toggle_tools(crate::ui::sidebar::ToolsTab::Project);
                true
            }
            Action::QuickOpen => {
                self.open_palette(PaletteMode::Files);
                true
            }
            Action::PrevBlock => {
                self.scroll_blocks_with(|blocks, vh| {
                    blocks.select_prev(vh);
                });
                true
            }
            Action::NextBlock => {
                self.scroll_blocks_with(|blocks, vh| {
                    blocks.select_next(vh);
                });
                true
            }
            Action::HistorySearch => {
                self.open_history_search();
                true
            }
            Action::OpenStats => {
                // Both take the terminals' place: one at a time.
                if !self.close_settings() {
                    return true;
                }
                self.completion = None;
                self.start_ai_scan();
                self.prompt = Prompt::Stats(StatsPanelState::default());
                self.schedule_redraw();
                true
            }
            Action::PauseHistory => {
                let paused = !self.suggest.history().is_paused();
                if paused {
                    // Time used until now still counts.
                    self.flush_active_time();
                }
                self.suggest.history_mut().set_paused(paused);
                self.active_timer.discard();
                let text = if paused {
                    "History paused until you resume it or restart xlr8"
                } else {
                    "History resumed"
                };
                self.push_toast(ToastKind::Info, text.to_owned());
                true
            }
            Action::ClearHistory => {
                let removed = self.suggest.history().len();
                self.suggest.history_mut().clear();
                if let Some(store) = &self.history_store {
                    store.send(StoreEvent::ClearHistory);
                }
                for tab in self.tabs.tabs_mut() {
                    tab.history_nav.clear();
                }
                self.reset_history_search();
                self.push_toast(
                    ToastKind::Info,
                    format!("History cleared ({removed} entries)"),
                );
                true
            }
            Action::ResetStats => {
                self.stats = Stats::default();
                if let Some(store) = &self.history_store {
                    store.send(StoreEvent::ResetStats);
                }
                self.push_toast(ToastKind::Info, "Statistics reset".to_owned());
                true
            }
        }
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

fn link_modifier(mods: Mods) -> bool {
    if cfg!(target_os = "macos") {
        mods.super_key()
    } else {
        mods.ctrl()
    }
}

/// Opens `uri` with the system handler, if its scheme is allowed. Does not
/// block: the handler runs detached.
/// Overlay text for the warnings of a reload: `config.json: <first> (+N
/// more)`. Theme warnings already name their file.
fn notice_text(warnings: &[ConfigWarning]) -> Option<String> {
    let first = warnings.first()?;
    // A theme file names itself; anything else is in config.json.
    let mut text = if ["themes/", "code-themes/"]
        .iter()
        .any(|dir| first.path.starts_with(dir))
    {
        first.to_string()
    } else {
        format!("config.json: {first}")
    };
    if warnings.len() > 1 {
        text.push_str(&format!(" (+{} more)", warnings.len() - 1));
    }
    Some(text)
}

/// Which parts of the settings changed between two reloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct SettingsDiff {
    /// Font or padding: new metrics, atlas, resize.
    font: bool,
    /// `ui_scale`: chrome insets, UI text cache, resize.
    ui_scale: bool,
    layout: bool,
    blocks_or_editor: bool,
    theme: bool,
    /// Cursor style, scrollback or word separators: `Term::set_options`.
    term: bool,
    option_as_meta: bool,
    /// Measures of the interface (SPEC 27): density, corner radius, text
    /// size, status bar or mosaic style.
    shape: bool,
    /// `appearance.opacity` or `backdrop`, or the theme's tone under them.
    transparency: bool,
    /// Anything else (keymap, behavior flags, default_profile…):
    /// stored, no work and no frame.
    other: bool,
}

impl SettingsDiff {
    fn new(old: &Settings, new: &Settings) -> Self {
        let (a, b) = (&old.config, &new.config);
        let font = a.font != b.font
            || a.padding != b.padding
            || a.layout.content_zoom != b.layout.content_zoom;
        let ui_scale = a.ui_scale != b.ui_scale;
        let layout = a.layout.mode != b.layout.mode
            || a.layout.sidebar_width != b.layout.sidebar_width
            || a.layout.tools_width != b.layout.tools_width
            || a.layout.sidebar_open != b.layout.sidebar_open;
        let blocks_or_editor = a.blocks != b.blocks || a.editor != b.editor;
        let theme = old.theme != new.theme;
        let term = a.cursor != b.cursor
            || a.scrollback_lines != b.scrollback_lines
            || a.behavior.word_separators != b.behavior.word_separators;
        let option_as_meta = a.behavior.option_as_meta != b.behavior.option_as_meta;
        let transparency = a.appearance.opacity != b.appearance.opacity
            || a.appearance.backdrop != b.appearance.backdrop
            || (b.appearance.opacity < 1.0 && old.theme.variant != new.theme.variant);
        let shape = a.appearance.shape() != b.appearance.shape()
            || a.layout.sessions_zoom != b.layout.sessions_zoom
            || a.layout.tools_zoom != b.layout.tools_zoom
            || a.layout.status_bar != b.layout.status_bar
            || a.layout.mosaic != b.layout.mosaic;
        Self {
            font,
            ui_scale,
            layout,
            blocks_or_editor,
            theme,
            term,
            option_as_meta,
            shape,
            transparency,
            other: old != new
                && !(font
                    || ui_scale
                    || layout
                    || blocks_or_editor
                    || theme
                    || term
                    || option_as_meta
                    || shape),
        }
    }

    fn any(self) -> bool {
        self != Self::default()
    }

    /// Whether the window content changes: a frame is needed.
    fn visible(self) -> bool {
        self.font
            || self.ui_scale
            || self.layout
            || self.blocks_or_editor
            || self.theme
            || self.term
            || self.shape
            || self.transparency
    }
}

/// Hands the interface measures of `config` to the painters (SPEC 27).
fn apply_ui_globals(config: &crate::config::Config) {
    crate::ui::design::set_shape(config.appearance.shape());
    statusbar::set_visible(config.layout.status_bar.visible);
    crate::ui::mosaic::set_style(config.layout.mosaic);
    crate::project::env::set_hide_values(config.project.hide_env_values);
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

fn open_link(uri: &str) {
    if !allowed_scheme(uri) {
        log::debug!("link not opened, scheme not allowed: {uri}");
        return;
    }
    if let Err(err) = open::that_detached(uri) {
        log::warn!("failed to open {uri}: {err}");
    }
}

/// A handler of a key; `true` takes it.
type KeyStage = fn(&mut App, &KeyEvent, &ActiveEventLoop) -> bool;
/// A handler of the pointer's motion; `true` takes it.
type PointerStage = fn(&mut App, &Motion) -> bool;
/// A handler of a mouse button; `true` takes it.
type MouseStage = fn(&mut App, &Click, &ActiveEventLoop) -> bool;
/// A handler of the wheel; `true` takes it.
type WheelStage = fn(&mut App, &Wheel) -> bool;

/// A move of the pointer, in physical pixels.
struct Motion {
    position: PhysicalPosition<f64>,
    now: Instant,
    px: f32,
    py: f32,
}

/// A mouse button that goes down or up.
struct Click {
    pressed: bool,
    button: MouseButton,
    pos: [f32; 2],
}

/// A turn of the wheel with the pointer at `px`, `py`; `line` is the height
/// of a row of the interface.
struct Wheel {
    delta: MouseScrollDelta,
    px: f32,
    py: f32,
    line: f32,
}

/// Who gets a key first. The order is behavior: a test fixes it.
const KEY_ORDER: &[(&str, KeyStage)] = &[
    ("closing", App::key_closing),
    ("question", App::key_question),
    ("files_drag", App::key_files_drag),
    ("app_menu", App::key_app_menu),
    ("panels", App::key_panels),
    ("settings", App::key_settings),
    ("prompt", App::key_prompt),
    ("tools_window", App::key_tools_window),
    ("quick_open", App::key_quick_open),
    ("focused", App::key_focused),
];

/// Who gets a move of the pointer first.
const POINTER_ORDER: &[(&str, PointerStage)] = &[
    ("scrollbars", App::pointer_scrollbars),
    ("panel_edges", App::pointer_panel_edges),
    ("side_panel", App::pointer_side_panel),
    ("mosaic", App::pointer_mosaic),
    ("session_drag", App::pointer_session_drag),
    ("drags", App::pointer_drags),
    ("window_border", App::pointer_window_border),
    ("hover", App::pointer_hover),
    ("terminal", App::pointer_terminal),
];

/// Who gets a mouse button first.
const MOUSE_ORDER: &[(&str, MouseStage)] = &[
    ("closing", App::mouse_closing),
    ("app_menu", App::mouse_app_menu),
    ("remote_question", App::mouse_remote_question),
    ("remote_widgets", App::mouse_remote_widgets),
    ("scrollbars", App::mouse_scrollbars),
    ("settings", App::mouse_settings),
    ("question", App::mouse_question),
    ("clients", App::mouse_clients),
    ("file_question", App::mouse_file_question),
    ("welcome", App::mouse_welcome),
    ("leave_fields", App::mouse_leave_fields),
    ("commit_message", App::mouse_commit_message),
    ("leave_lists", App::mouse_leave_lists),
    ("files_edit", App::mouse_files_edit),
    ("profile_menu", App::mouse_profile_menu),
    ("completion", App::mouse_completion),
    ("stats", App::mouse_stats),
    ("history_search", App::mouse_history_search),
    ("branch_picker", App::mouse_branch_picker),
    ("palette", App::mouse_palette),
    ("middle", App::mouse_middle),
    ("menus", App::mouse_menus),
    ("right", App::mouse_right),
    ("left", App::mouse_left),
    ("links", App::mouse_links),
    ("terminal", App::mouse_terminal),
];

/// Who gets the wheel first.
const WHEEL_ORDER: &[(&str, WheelStage)] = &[
    ("settings", App::wheel_settings),
    ("stats", App::wheel_stats),
    ("profile_menu", App::wheel_profile_menu),
    ("palette", App::wheel_palette),
    ("float", App::wheel_float),
    ("clients", App::wheel_clients),
    ("viewer", App::wheel_viewer),
    ("tabs", App::wheel_tabs),
    ("commit_message", App::wheel_commit_message),
    ("changes", App::wheel_changes),
    ("files", App::wheel_files),
    ("sessions", App::wheel_sessions),
    ("input_editor", App::wheel_input_editor),
    ("blocks", App::wheel_blocks),
    ("terminal", App::wheel_terminal),
];

/// What has the keyboard when a shortcut arrives.
#[derive(Debug, Clone, Copy, Default)]
struct ShortcutFocus {
    /// There is an active tab.
    tab: bool,
    /// The input editor has the keyboard.
    editor: bool,
    /// The active tab shows its blocks.
    blocks: bool,
    /// The program uses the alternate screen (less, vim).
    alt_screen: bool,
    /// An endpoint window of the API client.
    endpoint: bool,
}

/// Whether xlr8 takes `action`; if not, its key goes to the program.
/// `CopyOrInterrupt` also needs a selection: [`App::perform`] decides.
fn takes_shortcut(action: Action, focus: &ShortcutFocus) -> bool {
    match action {
        // The alternate screen has no scrollback.
        Action::ScrollPageUp
        | Action::ScrollPageDown
        | Action::ScrollTop
        | Action::ScrollBottom => focus.blocks || !focus.alt_screen,
        // Only an endpoint window sends.
        Action::ApiSend => focus.endpoint,
        Action::SqlRun | Action::SqlRunAll | Action::ToggleSqlPanel => cfg!(feature = "sql"),
        // Only at the input editor: elsewhere Ctrl+L belongs to the shell.
        Action::ClearScreen => focus.editor,
        Action::ClearBlocks => focus.tab,
        Action::PrevBlock | Action::NextBlock => focus.blocks,
        // Only the input editor has a history search; elsewhere (classic
        // mode, TUIs, a running command) `Ctrl+R` goes to the program.
        Action::HistorySearch => focus.editor,
        _ => true,
    }
}

/// Lines a scroll shortcut moves, up positive.
fn scroll_lines(action: Action, rows: i32, history: i32) -> i32 {
    match action {
        Action::ScrollPageUp => rows,
        Action::ScrollPageDown => -rows,
        Action::ScrollTop => history,
        _ => -history,
    }
}

/// Whether `event` changes what the saved session holds.
fn changes_session(event: &UserEvent) -> bool {
    matches!(
        event,
        UserEvent::CommandLogChanged(_)
            | UserEvent::Title(..)
            | UserEvent::ResetTitle(_)
            | UserEvent::TabSpawned { .. }
            | UserEvent::SettingsReloaded { .. }
    )
}

/// Whether `event` may change what the detached windows show: titles, git,
/// highlights. Not the frequent events that only touch the main window.
fn may_change_detached(event: &UserEvent) -> bool {
    match event {
        UserEvent::PtyOutput(_) | UserEvent::AppUsageUpdated(_) => false,
        UserEvent::Remote(event) => !event.is_query(),
        _ => true,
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

/// Whether `command` runs a program that uses `Ctrl+B` itself.
fn uses_ctrl_b(command: &str) -> bool {
    const PROGRAMS: [&str; 8] = ["tmux", "byobu", "vim", "nvim", "vi", "less", "man", "more"];
    command
        .split_whitespace()
        // `FOO=1 sudo vim x`: the program after assignments and `sudo`.
        .find(|word| !word.contains('=') && *word != "sudo")
        .and_then(|word| word.rsplit(['/', '\\']).next())
        .map(|name| name.trim_end_matches(".exe"))
        .is_some_and(|name| PROGRAMS.contains(&name))
}

/// What a key in the search bar asks for.
#[derive(Debug, Clone, Copy)]
enum SearchStep {
    /// The query or its options changed: search again from the bottom.
    Query,
    Older,
    Newer,
}

/// The search bar: `Find: <query>  [Aa] [.*]`. An option in brackets is
/// on; off, it shows without them. A bad regex turns the bar red; a query
/// without matches says so.
fn search_bar(state: &SearchState) -> OverlayBar {
    let option = |on: bool, label: &str| {
        if on {
            format!("[{label}]")
        } else {
            format!(" {label} ")
        }
    };
    let mut text = format!(
        "Find: {}  {} {}",
        state.query,
        option(state.case_sensitive, "Aa"),
        option(state.regex, ".*")
    );
    if !state.error && !state.query.is_empty() && state.current.is_none() {
        text.push_str("  No matches");
    }
    OverlayBar {
        text,
        style: if state.error {
            BarStyle::Error
        } else {
            BarStyle::Normal
        },
    }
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
        // Output of a tab with a window of its own, and a paste for one,
        // are handled in that window (v0.19.0).
        if let Some(index) = self.detached_route(&event) {
            self.in_detached(index, |app| app.user_event(event_loop, event));
            return;
        }
        if self.solo.is_none() && may_change_detached(&event) {
            self.redraw_detached();
        }
        if changes_session(&event) {
            self.mark_session_dirty();
        }
        match event {
            UserEvent::PtyOutput(tab_id) => {
                let is_active = self.tabs.active_id() == Some(tab_id);
                let Some(tab) = self.tabs.get_mut(tab_id) else {
                    return;
                };
                tab.session.ack_output();
                if is_active {
                    if let Some(renderer) = &mut self.renderer {
                        renderer.note_activity(Instant::now());
                    }
                    // Output that changed nothing visible costs no frame;
                    // under the opaque settings screen nothing is visible
                    // (the damage stays for the frame after it closes).
                    if self.settings_ui.is_none() && has_damage(&mut tab.session.term().lock()) {
                        // `--bench typing`, classic phase: the echo is in.
                        if let Some((_, shown)) = self
                            .bench
                            .as_mut()
                            .and_then(|r| r.typing.as_mut())
                            .and_then(|t| t.pending.as_mut())
                        {
                            *shown = true;
                        }
                        self.schedule_redraw();
                    }
                } else {
                    // A window of the mosaic that is not focused shows its
                    // screen: redrawn (v0.17.0).
                    if self.settings_ui.is_none() && self.visible_panes().contains(&tab_id) {
                        self.schedule_redraw();
                    }
                    let Some(tab) = self.tabs.get_mut(tab_id) else {
                        return;
                    };
                    // Background tabs never trigger grid redraws. In classic mode
                    // (without shell integration), mark Running on first output.
                    let integrated = tab
                        .session
                        .command_log()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .is_integrated();
                    if !integrated
                        && self
                            .tabs
                            .set_background_activity(tab_id, TabActivity::Running)
                    {
                        self.schedule_redraw();
                    }
                }
            }
            UserEvent::AiUsageReady(stats) => {
                self.ai_stats = Some(*stats);
                self.ai_scanning = false;
                if matches!(self.prompt, Prompt::Stats(_)) {
                    self.schedule_redraw();
                }
            }
            UserEvent::CommandLogChanged(tab_id) => {
                self.on_task_log(tab_id);
                let is_active = self.tabs.active_id() == Some(tab_id);
                let Some(tab) = self.tabs.get_mut(tab_id) else {
                    return;
                };
                tab.session.ack_command_log();
                log_command_log(&tab.session);
                let cwd = tab.session.cwd();
                let (running, running_cmd, finished, newly_finished) = {
                    let log = tab
                        .session
                        .command_log()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let (mut newly_finished, last) = collect_finished(
                        log.records(),
                        tab.last_recorded_cmd_id,
                        tab.private_cmd_id,
                        tab.project_root.as_deref(),
                    );
                    tab.last_recorded_cmd_id = last;
                    // A folder of the host is not a folder here (SPEC 36).
                    if tab.session.ssh().is_some() {
                        for finished in &mut newly_finished {
                            finished.cwd = None;
                        }
                    }
                    if tab.private_cmd_id.is_some_and(|id| id <= last) {
                        tab.private_cmd_id = None;
                    }
                    let running = log
                        .records()
                        .back()
                        .is_some_and(|r| r.state == CommandState::Running);
                    let running_cmd = log
                        .records()
                        .back()
                        .filter(|r| r.state == CommandState::Running)
                        .and_then(|r| r.command.clone());
                    // Restored records (SPEC 14) finished in an earlier run.
                    let finished = log
                        .records()
                        .iter()
                        .rev()
                        .find(|r| r.finished_at.is_some() && !r.origin.is_restored())
                        .map(|r| (r.id, r.exit_code == Some(0)));
                    (running, running_cmd, finished, newly_finished)
                };
                let remote_title = tab.session.ssh().and_then(|ssh| {
                    let cwd = tab.session.remote_cwd()?;
                    let host = if cwd.host.is_empty() {
                        &ssh.target.host
                    } else {
                        &cwd.host
                    };
                    Some(crate::tabs::remote_title(host, &cwd.path))
                });
                let title_changed =
                    tab.running_command != running_cmd || tab.remote_title != remote_title;
                tab.running_command = running_cmd;
                tab.remote_title = remote_title;
                let cwd_changed = cwd.is_some() && cwd != tab.cwd;
                if cwd_changed {
                    tab.cwd = cwd.clone();
                    // New cwd (`OSC 7`): known project root right away,
                    // otherwise resolved by the suggest worker.
                    if let Some(cwd) = &cwd {
                        match self.suggest.project_root_of(cwd) {
                            Some(root) => tab.project_root = root.map(Path::to_path_buf),
                            None => tab.project_root = None,
                        }
                        self.suggest.preload(cwd);
                    }
                }
                let finished_id = finished.map(|(id, _)| id);
                let cmd_finished = finished_id.is_some() && finished_id != tab.last_finished_cmd_id;
                if cmd_finished {
                    tab.last_finished_cmd_id = finished_id;
                }
                // A stopped server leaves the Browser list (SPEC 14).
                let recheck = cmd_finished && !tab.ports.urls.is_empty();
                let mut chrome_changed = is_active || cwd_changed || title_changed;
                if title_changed && is_active {
                    self.sync_window_title();
                }
                if !is_active {
                    if let Some((_, ok)) = finished.filter(|_| cmd_finished) {
                        chrome_changed |= self
                            .tabs
                            .set_background_activity(tab_id, TabActivity::Finished { ok });
                    } else if running {
                        chrome_changed |= self
                            .tabs
                            .set_background_activity(tab_id, TabActivity::Running);
                    }
                }
                if let Some(cwd) = cwd
                    && (cwd_changed || cmd_finished)
                {
                    self.request_git_for(cwd, cmd_finished);
                }
                self.notify_long_commands(tab_id, &newly_finished);
                self.record_finished(newly_finished);
                if recheck {
                    self.recheck_ports(tab_id);
                }
                if is_active && cwd_changed {
                    self.sync_files_root(false);
                }
                if chrome_changed {
                    self.schedule_redraw();
                }
            }
            // In `--bench` the dump command may exit while its last bytes
            // are still being read; the sentinel title marks the real end.
            UserEvent::SshConfigLoaded(scan) => self.on_ssh_config(scan),
            UserEvent::SshStateChanged(_) => self.schedule_redraw(),
            UserEvent::SshForwardFailed { id, failure } => {
                if let Some(ssh) = self.tabs.get_mut(id).and_then(|t| t.session.ssh_mut()) {
                    ssh.forward_failed(failure);
                    self.schedule_redraw();
                }
            }
            UserEvent::SshTestDone(profile, result) => self.on_ssh_test(profile, result),
            UserEvent::SshSecretsChecked(status) => self.on_ssh_secrets(status),
            UserEvent::SshKeyPicked { profile, path } => self.on_ssh_key(&profile, path),
            UserEvent::SshPasswordRejected(_) => self.push_toast(
                ToastKind::Warning,
                "Saved password was rejected · Update in Settings".to_owned(),
            ),
            UserEvent::PtyExited(_tab_id) if self.bench.is_some() => {
                log::info!("bench: dump command exited, waiting for the sentinel");
            }
            UserEvent::PtyExited(tab_id)
                if self
                    .tabs
                    .get(tab_id)
                    .is_some_and(|t| t.session.ssh().is_some()) =>
            {
                self.on_ssh_exit(tab_id, event_loop);
            }
            UserEvent::PtyExited(tab_id) => self.close_tab(tab_id, event_loop),
            UserEvent::SshReconnected { id, session } => self.on_ssh_reconnected(id, session),
            UserEvent::BenchDone if self.bench.is_some() => {
                // `--bench remote` dumps three times before it ends.
                if !self.bench_remote_dump_done() {
                    self.finish_bench(event_loop);
                }
            }
            UserEvent::BenchDone => log::debug!("bench sentinel title outside --bench"),
            UserEvent::Title(tab_id, title) => {
                let is_active = self.tabs.active_id() == Some(tab_id);
                let Some(tab) = self.tabs.get_mut(tab_id) else {
                    return;
                };
                let normalized = (!title.trim().is_empty()).then_some(title);
                if tab.osc_title == normalized {
                    return;
                }
                tab.osc_title = normalized;
                if is_active {
                    self.sync_window_title();
                }
                self.schedule_redraw();
            }
            UserEvent::ResetTitle(tab_id) => {
                let is_active = self.tabs.active_id() == Some(tab_id);
                let Some(tab) = self.tabs.get_mut(tab_id) else {
                    return;
                };
                if tab.osc_title.is_none() {
                    return;
                }
                tab.osc_title = None;
                if is_active {
                    self.sync_window_title();
                }
                self.schedule_redraw();
            }
            UserEvent::Bell(tab_id) => {
                let is_active = self.tabs.active_id() == Some(tab_id);
                let Some(tab) = self.tabs.get_mut(tab_id) else {
                    return;
                };
                // A bell during the flash restarts it.
                tab.bell.show(Instant::now());
                if is_active {
                    self.schedule_redraw();
                }
            }
            UserEvent::Paste(PasteTarget::Pty, text) => self.request_paste(text),
            // Ctrl+V with no text in the clipboard: `^V` for the program.
            UserEvent::Paste(PasteTarget::PtyOrLiteral, text) if text.is_empty() => {
                if let Some(session) = self.active_session() {
                    session.write(&[0x16]);
                }
            }
            UserEvent::Paste(PasteTarget::PtyOrLiteral, text) => self.request_paste(text),
            UserEvent::Paste(PasteTarget::ScmMessage, text) => self.scm_message_paste(&text),
            UserEvent::Paste(PasteTarget::CodeEditor, text) => self.editor_paste(&text),
            UserEvent::Paste(PasteTarget::ApiField, text) => self.api_paste(&text),
            #[cfg(feature = "sql")]
            UserEvent::Paste(PasteTarget::SqlField, text) => self.sql_paste(&text),
            #[cfg(feature = "sql")]
            UserEvent::Sql(event) => self.on_sql_event(*event),
            UserEvent::Paste(PasteTarget::ViewerSearch, text) => self.viewer_search_paste(&text),
            UserEvent::Paste(PasteTarget::SettingsField, text) => {
                if let Some(state) = &mut self.settings_ui {
                    let outcome = state.paste_edit(&text);
                    self.run_settings_side_effects(outcome);
                }
            }
            UserEvent::Paste(PasteTarget::SettingsJson, text) => {
                if let Some(json) = self.settings_ui.as_mut().and_then(|s| s.json.as_mut()) {
                    json.paste(&text, Instant::now());
                    self.schedule_redraw();
                }
            }
            UserEvent::Paste(PasteTarget::InputEditor, text) => {
                if let Some(tab) = self.tabs.active_mut() {
                    tab.editor.paste(&text);
                    self.schedule_redraw();
                }
            }
            UserEvent::Paste(PasteTarget::UtilityInput, text) => self.utility_paste(&text),
            UserEvent::Paste(PasteTarget::SearchQuery, text) => {
                let first_line = text.lines().next().unwrap_or_default();
                match &mut self.prompt {
                    Prompt::Search => {
                        if let Some(tab) = self.tabs.active_mut() {
                            tab.search.query.push_str(first_line);
                            self.run_search(SearchStep::Query);
                        }
                    }
                    Prompt::RenameTab { text: buf, .. } => {
                        buf.push_str(first_line);
                        self.schedule_redraw();
                    }
                    Prompt::SidebarSearch | Prompt::FloatSearch => {
                        let section = self.search_section();
                        self.sidebar.filter_mut_for(section).push_str(first_line);
                        self.files_filter_changed();
                        self.schedule_redraw();
                    }
                    Prompt::BrowserUrl => {
                        let line = first_line.to_owned();
                        self.browser_url_paste(&line);
                    }
                    Prompt::ProjectSearch => self.project_search_paste(first_line),
                    Prompt::FilesInlineEdit => {
                        self.files_inline_paste(first_line);
                    }
                    Prompt::Palette(p) if p.form.is_some() => {
                        self.palette_type(text.trim_end_matches(['\n', '\r']));
                    }
                    Prompt::Palette(_) => self.palette_type(first_line),
                    _ => {}
                }
            }
            // OSC 52 copy from the app (write-only: reads are ignored).
            UserEvent::ClipboardStore(_tab_id, kind, text) => self.clipboard.store(kind, text),
            UserEvent::SettingsReloaded {
                settings,
                warnings,
                changed_at,
            } => {
                for warning in &warnings {
                    log::warn!("config: {warning}");
                }
                // A new auto-fetch interval starts its clock again.
                if settings.config.source_control.auto_fetch_minutes
                    != self.settings.config.source_control.auto_fetch_minutes
                {
                    self.auto_fetch.reset();
                }
                if settings.config.code_editor.theme != self.settings.config.code_editor.theme
                    && let Some(worker) = &self.settings_worker
                {
                    worker.send(SettingsJob::LoadCodeThemes);
                }
                if self.apply_settings(*settings, changed_at)
                    && let Some(text) = notice_text(&warnings)
                {
                    self.push_toast(ToastKind::Warning, text);
                }
                self.on_editor_lint_config_changed();
                if let Some(state) = &mut self.settings_ui {
                    state.set_values(
                        serde_json::to_value(&self.settings.config).unwrap_or_default(),
                    );
                    // A theme file may have changed: refresh the gallery.
                    if let Some(worker) = &self.settings_worker {
                        worker.send(SettingsJob::LoadThemes);
                        // And config.json may differ from the editor's copy.
                        if state.json.is_some() {
                            worker.send(SettingsJob::LoadConfigText);
                        }
                    }
                    self.schedule_redraw();
                }
            }
            UserEvent::HistoryLoaded {
                history,
                stats,
                warnings,
            } => {
                let paused = self.suggest.history().is_paused();
                *self.suggest.history_mut() = *history;
                self.suggest.history_mut().set_paused(paused);
                self.stats = *stats;
                // Commands recorded before the load were already sent to the
                // store (which applies them after loading): replay them here.
                if !self.history_loaded {
                    self.history_loaded = true;
                    for cmd in std::mem::take(&mut self.preload_records) {
                        self.suggest.history_mut().record(&cmd);
                        self.stats.record(&cmd);
                    }
                }
                self.reset_history_search();
                for warning in warnings {
                    self.push_toast(ToastKind::Warning, warning);
                }
            }
            UserEvent::CodeThemesChanged => {
                if let Some(worker) = &self.settings_worker {
                    worker.send(SettingsJob::LoadCodeThemes);
                }
            }
            UserEvent::CodeThemesLoaded { themes, warnings } => {
                for warning in &warnings {
                    log::warn!("code theme: {warning}");
                }
                if let Some(text) = notice_text(&warnings) {
                    self.push_toast(ToastKind::Warning, text);
                }
                if let Some(state) = &mut self.settings_ui {
                    state.code_themes = Some(themes.clone());
                }
                self.code_themes = themes;
                self.refresh_code_colors();
                self.schedule_redraw();
            }
            UserEvent::SettingsError(err) => {
                log::warn!("config: {err}; keeping the previous settings");
                self.push_toast(ToastKind::Error, err);
            }
            UserEvent::GitStatusUpdated {
                generation,
                cwd,
                status,
            } => {
                if generation >= self.git_generation {
                    self.git_generation = generation;
                }
                // Branches for completion follow every status refresh.
                let in_repo = status.is_some();
                if self.tabs.update_git_status_for_cwd(&cwd, status) {
                    self.schedule_redraw();
                }
                if in_repo
                    && self.bench.is_none()
                    && let Some(Some(root)) = self.suggest.project_root_of(&cwd)
                {
                    self.git_worker.request_refs(root.to_path_buf());
                }
            }
            UserEvent::ProjectRootResolved { cwd, root } => {
                self.files_repo_root_resolved(&cwd, root.as_ref());
                for tab in self.tabs.tabs_mut() {
                    if tab.cwd.as_deref() == Some(cwd.as_path()) {
                        tab.project_root.clone_from(&root);
                    }
                }
                if let Some(root) = &root
                    && self.bench.is_none()
                {
                    self.git_worker.request_refs(root.clone());
                }
                self.suggest.set_project_root(cwd, root);
            }
            UserEvent::GitRefsUpdated { root, refs } => self.suggest.set_git_refs(root, refs),
            UserEvent::BundleInspected { path, preview } => match preview {
                Ok(preview) => {
                    if let Some(state) = &mut self.settings_ui {
                        state.import_preview = Some((path, preview));
                        self.schedule_redraw();
                    }
                }
                Err(err) => self.push_toast(ToastKind::Error, format!("Cannot import: {err}")),
            },
            UserEvent::ThemesLoaded { cards, warnings } => {
                if let Some(state) = &mut self.settings_ui {
                    state.themes = Some(cards);
                    state.theme_warnings = warnings;
                    self.schedule_redraw();
                }
            }
            UserEvent::SettingsValidated { seq, diagnostics } => {
                if let Some(json) = self.settings_ui.as_mut().and_then(|s| s.json.as_mut())
                    && json.validated(seq, diagnostics)
                {
                    self.schedule_redraw();
                }
            }
            UserEvent::ConfigTextLoaded { text } => match text {
                Ok(text) => {
                    if let Some(json) = self.settings_ui.as_mut().and_then(|s| s.json.as_mut()) {
                        json.disk_text_arrived(text, Instant::now());
                        self.schedule_redraw();
                    }
                }
                Err(err) => {
                    self.push_toast(ToastKind::Error, format!("Cannot read config.json: {err}"))
                }
            },
            UserEvent::SettingsJobDone { message, error } => {
                let kind = if error {
                    ToastKind::Error
                } else {
                    ToastKind::Info
                };
                self.push_toast(kind, message);
            }
            UserEvent::DirListed {
                generation,
                node,
                entries,
                truncated,
            } => self.on_dir_listed(generation, node, entries, truncated),
            UserEvent::ScmDone { id, repo, result } => self.on_scm_done(id, &repo, result),
            UserEvent::ScmCloneFolder { url, dir } => self.scm_clone_into(url, dir),
            UserEvent::Ai(reply) => self.on_ai_reply(reply),
            UserEvent::RepoInfoUpdated {
                generation,
                root,
                info,
            } => self.on_repo_info_updated(generation, &root, info),
            UserEvent::ChangesUpdated {
                generation,
                root,
                changes,
            } => self.on_changes_updated(generation, root, changes),
            UserEvent::FsChanged { dirs, files } => self.on_fs_changed(&dirs, files),
            UserEvent::FsOpDone {
                request,
                kind,
                result,
            } => self.on_fs_op_done(request, kind, result),
            UserEvent::AppUsageUpdated(usage) => {
                if self.settings.config.ui.show_app_usage {
                    let changed = self.app_usage.is_none_or(|prev| !prev.same_display(&usage));
                    self.app_usage = Some(usage);
                    if changed && self.settings_ui.is_none() {
                        self.schedule_redraw();
                    }
                }
            }
            UserEvent::Toast { kind, message } => self.push_toast(kind, message),
            UserEvent::EditorsDetected(editors) => self.on_editors_detected(editors),
            UserEvent::Api(event) => {
                self.on_api_event(*event);
                self.api_after_load();
            }
            UserEvent::FileLoaded { request, result } => self.on_file_loaded(request, result),
            UserEvent::Highlighted {
                doc,
                version,
                lines,
                plain,
            } => self.on_highlighted(doc, version, lines, plain),
            UserEvent::FoldRangesReady {
                doc,
                version,
                ranges,
            } => self.on_fold_ranges_ready(doc, version, ranges),
            UserEvent::CssVariablesReady {
                doc,
                version,
                variables,
            } => self.on_css_variables_ready(doc, version, &variables),
            UserEvent::LocalDiagnosticsReady {
                doc,
                version,
                diagnostics,
            } => self.on_local_diagnostics_ready(doc, version, diagnostics),
            UserEvent::Lsp(ev) => self.on_lsp_event(*ev),
            UserEvent::ExtensionsUpdated {
                statuses,
                toast,
                installed,
            } => {
                if let Some((id, missing)) = installed {
                    self.lsp_install_ended(id, missing);
                }
                if let Some(state) = &mut self.settings_ui {
                    state.extension_statuses = statuses;
                }
                if let Some(ref mgr) = self.lsp_manager {
                    mgr.send(crate::lsp::manager::LspCommand::ClearCache);
                }
                // If an extension was just installed, immediately start LSP for already-open tabs!
                if let Some((msg, is_err)) = toast {
                    if !is_err && msg.starts_with("Installed ") {
                        self.lsp_reopen_open_tabs();
                    }
                    self.push_toast(
                        if is_err {
                            ToastKind::Warning
                        } else {
                            ToastKind::Info
                        },
                        msg,
                    );
                }
                self.schedule_redraw();
            }
            UserEvent::CliDiagnosticsReady {
                request,
                doc,
                tool,
                diagnostics,
                error,
            } => self.on_cli_diagnostics_ready(request, doc, tool, diagnostics, error),
            UserEvent::DocumentFormatted {
                request,
                doc,
                version,
                tool,
                result,
            } => self.on_document_formatted(request, doc, version, tool, result),
            UserEvent::FileSaved {
                request,
                path,
                version,
                mtime,
                error,
            } => self.on_file_saved(request, path, version, mtime, error),
            UserEvent::SearchDone { request, matches } => self.on_search_done(request, matches),
            UserEvent::DiffReady {
                request,
                version,
                result,
                media,
            } => self.on_diff_ready(request, version, result, media),
            UserEvent::MediaOpened {
                doc,
                details,
                content,
            } => self.on_media_opened(doc, details, content),
            UserEvent::MediaFailed { doc, error } => self.on_media_failed(doc, error),
            UserEvent::MarkdownParsed { doc, document } => self.on_markdown_parsed(doc, document),
            UserEvent::SnippetHighlighted { key, lines } => {
                self.on_snippet_highlighted(key, lines);
            }
            UserEvent::MarkdownImageReady { key, result } => {
                self.on_markdown_image_ready(key, result);
            }
            UserEvent::MermaidRendered { hash, result } => {
                self.on_mermaid_rendered(hash, result);
            }
            UserEvent::CopiedImage {
                width,
                height,
                pixels,
            } => self.clipboard.store_image(width, height, pixels),
            UserEvent::SvgRasterized {
                doc,
                request,
                image,
                size,
            } => self.on_svg_rasterized(doc, request, image, size),
            UserEvent::PdfPageRendered {
                doc,
                request,
                page,
                image,
                thumbnail,
            } => self.on_pdf_page(doc, request, page, thumbnail, image),
            UserEvent::PdfTextReady { doc, page, runs } => self.on_pdf_text(doc, page, runs),
            UserEvent::IndexProgress {
                generation,
                paths,
                done,
                truncated,
            } => {
                if generation & crate::project::files::QUICK_INDEX != 0 {
                    self.on_quick_index(generation, paths, done, truncated);
                } else {
                    self.on_index_progress(generation, paths, done, truncated);
                }
            }
            #[cfg(target_os = "macos")]
            UserEvent::QuitRequested => self.request_close(event_loop),
            // The editor repaints its command with the answer.
            UserEvent::CommandPathChecked => self.schedule_redraw(),
            // Listings arrived: resolve a pending Tab press or refilter an open popup.
            UserEvent::SuggestCacheUpdated { path } => {
                if self.pending_tab.is_some() {
                    self.resolve_pending_tab();
                } else if self.completion.is_some() {
                    self.refresh_completion();
                }
                self.bench_perf_on_cache_updated(&path);
            }
            UserEvent::TabSpawned {
                id,
                profile,
                mut session,
                initial_cwd,
            } => {
                let size = self.current_term_size();
                session.resize(size);
                let mut tab = Tab::new(id, *session, profile, initial_cwd);
                // Asked from the phone: no change of focus or view (SPEC 29).
                if self.take_remote_spawn(id) {
                    tab.group = self.spawn_groups.remove(&id).unwrap_or(tab.group);
                    let index = self.group_end(tab.group);
                    self.tabs.insert_at(index, tab);
                    self.tidy_groups();
                    self.relayout();
                    self.schedule_redraw();
                    return;
                }
                // «Run in Terminal»: the command, typed ahead of the prompt.
                if let Some(command) = self.spawn_commands.remove(&id) {
                    tab.session.write(format!("{command}\r").as_bytes());
                }
                tab.task = self.pending_tasks.remove(&id).map(Box::new);
                tab.group = match self.spawn_groups.remove(&id) {
                    Some(group) => group,
                    None => self.current_group(),
                };
                self.mosaic.app_focus = false;
                let Some(tab) = self.place_spawned(tab) else {
                    self.relayout();
                    return;
                };
                if let Some(pending) = self.take_pending_restore(id) {
                    self.place_restored_tab(tab, &pending);
                    self.schedule_redraw();
                } else {
                    // After the last window of its group.
                    let index = self.group_end(tab.group);
                    self.tabs.insert_at(index, tab);
                    self.tabs.activate_id(id);
                    self.on_active_tab_changed();
                }
                self.tidy_groups();
                self.relayout();
                self.bench_perf_on_tab_spawned(Instant::now());
            }
            UserEvent::Remote(event) => self.on_remote_event(*event),
            UserEvent::Update(event) => self.on_update_event(event, event_loop),
            UserEvent::Project(event) => self.on_project_event(*event),
            UserEvent::ProjectSearch(event) => self.on_search_event(*event),
            UserEvent::SessionSaved => self.on_session_saved(event_loop),
            UserEvent::BrowserOpenFailed(message) => self.push_toast(ToastKind::Error, message),
            UserEvent::Browser(view, event) => {
                if self.browser.is_current(view) {
                    self.on_browser_event(event);
                }
            }
            UserEvent::Notify { tab, title, body } => self.on_osc_notify(tab, title, body),
            UserEvent::PortDetected { tab, url, port } => self.on_port_detected(tab, url, port),
            UserEvent::PortProbed {
                tab,
                port,
                listening,
            } => self.on_port_probed(tab, port, listening),
            UserEvent::SessionCleared => self.push_toast(
                ToastKind::Info,
                "Saved session cleared. The current tabs are saved again on the next change."
                    .to_owned(),
            ),
            UserEvent::TabSpawnFailed {
                id,
                profile_name,
                error,
            } => {
                self.pending_tasks.remove(&id);
                self.restored_tab_failed(id);
                self.take_remote_spawn(id);
                log::error!("failed to spawn tab ({profile_name}): {error}");
                self.push_toast(
                    ToastKind::Error,
                    format!("Could not start {profile_name}: {error}"),
                );
            }
        }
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
    fn a_shortcut_goes_to_the_program_when_xlr8_has_no_use_for_it() {
        let shell = ShortcutFocus {
            tab: true,
            ..ShortcutFocus::default()
        };
        let vim = ShortcutFocus {
            alt_screen: true,
            ..shell
        };
        let editor = ShortcutFocus {
            editor: true,
            blocks: true,
            ..shell
        };
        for scroll in [
            Action::ScrollPageUp,
            Action::ScrollPageDown,
            Action::ScrollTop,
            Action::ScrollBottom,
        ] {
            assert!(takes_shortcut(scroll, &shell));
            assert!(takes_shortcut(scroll, &editor));
            assert!(!takes_shortcut(scroll, &vim), "{scroll:?}");
        }
        for action in [
            Action::ClearScreen,
            Action::PrevBlock,
            Action::NextBlock,
            Action::HistorySearch,
        ] {
            assert!(takes_shortcut(action, &editor));
            assert!(!takes_shortcut(action, &shell), "{action:?}");
        }
        assert!(takes_shortcut(Action::ClearBlocks, &shell));
        assert!(!takes_shortcut(
            Action::ClearBlocks,
            &ShortcutFocus::default()
        ));
        assert!(!takes_shortcut(Action::ApiSend, &editor));
        assert!(takes_shortcut(
            Action::ApiSend,
            &ShortcutFocus {
                endpoint: true,
                ..shell
            }
        ));
        assert_eq!(
            takes_shortcut(Action::SqlRun, &shell),
            cfg!(feature = "sql")
        );
        for action in [Action::Copy, Action::Paste, Action::NewTab, Action::ZoomIn] {
            assert!(takes_shortcut(action, &vim));
        }
    }

    #[test]
    fn scroll_shortcuts_move_a_page_or_all_the_history() {
        assert_eq!(scroll_lines(Action::ScrollPageUp, 24, 900), 24);
        assert_eq!(scroll_lines(Action::ScrollPageDown, 24, 900), -24);
        assert_eq!(scroll_lines(Action::ScrollTop, 24, 900), 900);
        assert_eq!(scroll_lines(Action::ScrollBottom, 24, 900), -900);
    }

    #[test]
    fn only_some_events_save_the_session_or_redraw_the_detached_windows() {
        let id = TabId(1);
        let title = UserEvent::Title(id, "x".to_owned());
        assert!(changes_session(&title) && may_change_detached(&title));
        assert!(changes_session(&UserEvent::CommandLogChanged(id)));
        assert!(changes_session(&UserEvent::ResetTitle(id)));
        let output = UserEvent::PtyOutput(id);
        assert!(!changes_session(&output) && !may_change_detached(&output));
        let bell = UserEvent::Bell(id);
        assert!(!changes_session(&bell) && may_change_detached(&bell));
    }

    /// The first handler that takes an event wins: its place is behavior
    /// (SPEC 41).
    #[test]
    fn input_handlers_keep_their_order() {
        fn names<S>(order: &[(&'static str, S)]) -> Vec<&'static str> {
            order.iter().map(|(name, _)| *name).collect()
        }
        assert_eq!(
            names(KEY_ORDER),
            [
                "closing",
                "question",
                "files_drag",
                "app_menu",
                "panels",
                "settings",
                "prompt",
                "tools_window",
                "quick_open",
                "focused",
            ]
        );
        assert_eq!(
            names(POINTER_ORDER),
            [
                "scrollbars",
                "panel_edges",
                "side_panel",
                "mosaic",
                "session_drag",
                "drags",
                "window_border",
                "hover",
                "terminal",
            ]
        );
        assert_eq!(
            names(MOUSE_ORDER),
            [
                "closing",
                "app_menu",
                "remote_question",
                "remote_widgets",
                "scrollbars",
                "settings",
                "question",
                "clients",
                "file_question",
                "welcome",
                "leave_fields",
                "commit_message",
                "leave_lists",
                "files_edit",
                "profile_menu",
                "completion",
                "stats",
                "history_search",
                "branch_picker",
                "palette",
                "middle",
                "menus",
                "right",
                "left",
                "links",
                "terminal",
            ]
        );
        assert_eq!(
            names(WHEEL_ORDER),
            [
                "settings",
                "stats",
                "profile_menu",
                "palette",
                "float",
                "clients",
                "viewer",
                "tabs",
                "commit_message",
                "changes",
                "files",
                "sessions",
                "input_editor",
                "blocks",
                "terminal",
            ]
        );
    }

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
    fn notice_text_shows_first_warning_and_count() {
        assert_eq!(notice_text(&[]), None);
        let one = [ConfigWarning::new("font.size", "500 is out of range")];
        assert_eq!(
            notice_text(&one).as_deref(),
            Some("config.json: font.size: 500 is out of range")
        );
        let three = [
            ConfigWarning::new("themes/x.json: ansi.red", "bad color"),
            ConfigWarning::new("padding", "a"),
            ConfigWarning::new("theme", "b"),
        ];
        assert_eq!(
            notice_text(&three).as_deref(),
            Some("themes/x.json: ansi.red: bad color (+2 more)")
        );
    }

    #[test]
    fn settings_diff_detects_each_part() {
        let base = Settings::default();
        assert!(!SettingsDiff::new(&base, &base.clone()).any());

        let mut s = base.clone();
        s.config.font.size = 20.0;
        let d = SettingsDiff::new(&base, &s);
        assert!(d.font && !d.theme && !d.term && d.visible());

        let mut s = base.clone();
        s.config.padding = 8.0;
        assert!(SettingsDiff::new(&base, &s).font);

        let mut s = base.clone();
        s.config.ui_scale = 1.5;
        let d = SettingsDiff::new(&base, &s);
        assert!(d.ui_scale && !d.font && d.visible());

        let mut s = base.clone();
        s.theme = crate::config::theme::Theme::base(crate::config::theme::Variant::Light);
        let d = SettingsDiff::new(&base, &s);
        assert!(d.theme && !d.font && d.visible());

        let mut s = base.clone();
        s.config.scrollback_lines = 100;
        assert!(SettingsDiff::new(&base, &s).term);

        let mut s = base.clone();
        s.config.behavior.copy_on_select = !base.config.behavior.copy_on_select;
        let d = SettingsDiff::new(&base, &s);
        assert!(d.any() && d.other && !d.visible(), "{d:?}");

        let mut s = base.clone();
        s.keymap = crate::bindings::Keymap::defaults(crate::bindings::Platform::Macos);
        if s.keymap != base.keymap {
            let d = SettingsDiff::new(&base, &s);
            assert!(d.other && !d.visible());
        }
    }

    #[test]
    fn search_bar_text() {
        let mut state = SearchState::default();
        assert_eq!(search_bar(&state).text, "Find:    Aa   .* ");
        state.query = "foo".into();
        state.case_sensitive = true;
        let bar = search_bar(&state);
        assert_eq!(bar.text, "Find: foo  [Aa]  .*   No matches");
        assert_eq!(bar.style, BarStyle::Normal);
        state.error = true;
        let bar = search_bar(&state);
        assert!(!bar.text.contains("No matches"));
        assert_eq!(bar.style, BarStyle::Error);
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
    fn only_tmux_and_the_vi_family_keep_ctrl_b() {
        for keeps in [
            "tmux",
            "tmux attach -t 0",
            "sudo vim /etc/hosts",
            "EDITOR=x nvim a",
            "/usr/bin/less log",
            r"C:\tools\nvim.exe a",
        ] {
            assert!(uses_ctrl_b(keeps), "{keeps}");
        }
        for free in ["claude", "npx vim-thing", "lazygit", "htop", ""] {
            assert!(!uses_ctrl_b(free), "{free}");
        }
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
