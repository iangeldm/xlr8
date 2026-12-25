//! User configuration: `config.json`, themes and their on-disk locations
//! (SPEC 04).
//!
//! Parsing is tolerant: strict JSON syntax (an error rejects the whole file),
//! but with valid syntax every field is read on its own. A wrong type falls
//! back to that field's default, an out-of-range number is clamped and an
//! unknown key is ignored; each correction becomes a [`ConfigWarning`] and the
//! rest of the file still applies.

pub mod appearance;
pub mod code_theme;
pub mod contrast;
pub mod init;
pub mod patch;
pub mod paths;
pub mod schema;
pub mod ssh;
pub mod theme;
pub mod transfer;
pub mod watcher;

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

#[cfg(test)]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub use self::appearance::AppearanceConfig;
use self::paths::Paths;
use self::ssh::{SshConfig, SshGlobal};
use self::theme::{Theme, Variant};
use crate::bindings::{Keymap, Platform};
use crate::extensions::{ExtensionId, ExtensionSet};
use crate::lint::{CustomFormatterConfig, CustomLinterConfig, LinterOutputFormat};

/// Current `config.json` format version.
pub const CONFIG_VERSION: u32 = 1;

/// Migrations of `config.json`: entry `i` turns a version `i + 1` document
/// into version `i + 2`. Empty in v1.
const CONFIG_MIGRATIONS: &[fn(Value) -> Value] = &[];

/// Keys allowed at the root of `config.json`.
const CONFIG_KEYS: &[&str] = &[
    "$schema",
    "version",
    "font",
    "ui_scale",
    "padding",
    "cursor",
    "ui",
    "window",
    "scrollback_lines",
    "theme",
    "default_profile",
    "profiles",
    "behavior",
    "layout",
    "blocks",
    "editor",
    "history",
    "external_editor",
    "files",
    "code_editor",
    "diff",
    "session",
    "browser",
    "notifications",
    "source_control",
    "markdown",
    "project",
    "gpu",
    "appearance",
    "api",
    "sql",
    "remote",
    "updates",
    "ssh",
    "extensions",
    "keybindings",
];

pub const FONT_SIZE_RANGE: (f32, f32) = (6.0, 72.0);
pub const LINE_HEIGHT_RANGE: (f32, f32) = (1.0, 2.0);
pub const WEIGHT_RANGE: (u64, u64) = (100, 900);
pub const UI_SCALE_RANGE: (f32, f32) = (0.5, 3.0);
pub const PADDING_RANGE: (f32, f32) = (0.0, 64.0);
pub const SCROLLBACK_RANGE: (u64, u64) = (0, 100_000);
pub const SIDEBAR_WIDTH_RANGE: (f32, f32) = (160.0, 480.0);
/// Range of `layout.tools_width`.
pub const TOOLS_WIDTH_RANGE: (f32, f32) = (280.0, 1200.0);
/// Range of `layout.sessions_zoom`, `tools_zoom` and `content_zoom`.
pub const AREA_ZOOM_RANGE: (f32, f32) = (0.7, 1.6);
pub const EDITOR_MAX_HEIGHT_RANGE: (u64, u64) = (2, 32);
pub const HISTORY_MAX_ENTRIES_RANGE: (u64, u64) = (100, 100_000);
pub const SESSION_MAX_LINES_RANGE: (u64, u64) = (0, 50_000);
pub const SESSION_MAX_SAVE_DELAY_RANGE: (u64, u64) = (2, 60);
pub const SESSION_CLOSE_TIMEOUT_RANGE: (u64, u64) = (500, 10_000);
pub const LONG_COMMAND_SECS_RANGE: (u64, u64) = (0, 3_600);
pub const AUTO_FETCH_MINUTES_RANGE: (u64, u64) = (0, 1_440);
pub const GRAPH_PAGE_SIZE_RANGE: (u64, u64) = (50, 2_000);
pub const AI_MAX_DIFF_KB_RANGE: (u64, u64) = (4, 512);
pub const AI_RECENT_COMMITS_RANGE: (u64, u64) = (0, 50);
pub const REMOTE_LOCAL_PORT_RANGE: (u64, u64) = (1024, 65_535);
pub const REMOTE_HTTPS_PORT_RANGE: (u64, u64) = (1, 65_535);
pub const CODE_EDITOR_TAB_SIZE_RANGE: (u64, u64) = (1, 8);
pub const CODE_EDITOR_AUTO_SAVE_DELAY_RANGE: (u64, u64) = (300, 10_000);

/// Name of the theme used when `theme` is missing or does not exist.
pub const DEFAULT_THEME: &str = "xlr8 Dark";

/// xlr8 preferences (`config.json`). Every key is optional: missing keys use
/// their default. Changes apply when the file is saved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields, title = "xlr8 config.json"))]
pub struct Config {
    /// Format version of this file.
    #[cfg_attr(test, schemars(range(min = 1)))]
    pub version: u32,
    /// Terminal font.
    pub font: FontConfig,
    /// Interface scale (validated and stored; used from xlr8 0.7).
    #[cfg_attr(test, schemars(range(min = 0.5, max = 3.0)))]
    pub ui_scale: f32,
    /// Space between the window edge and the grid, in logical pixels.
    #[cfg_attr(test, schemars(range(min = 0.0, max = 64.0)))]
    pub padding: f32,
    /// Default cursor style. Applications can still change it (DECSCUSR).
    pub cursor: CursorConfig,
    /// Interface motion.
    pub ui: UiConfig,
    /// Main window.
    pub window: WindowConfig,
    /// Lines of history kept above the screen.
    #[cfg_attr(test, schemars(range(min = 0, max = 100_000)))]
    pub scrollback_lines: usize,
    /// Name of the active theme (bundled or in `themes/`), case-insensitive.
    pub theme: String,
    /// Name of the shell profile launched at startup (case-insensitive);
    /// `null` uses the platform default. `--profile` overrides it.
    pub default_profile: Option<String>,
    /// Shell profiles. One with the name of a detected profile replaces it;
    /// `"hidden": true` hides it.
    pub profiles: Vec<ProfileConfig>,
    /// Clipboard, paste and keyboard behavior.
    pub behavior: BehaviorConfig,
    /// Tabs and sidebar layout.
    pub layout: LayoutConfig,
    /// Command blocks view preferences.
    pub blocks: BlocksConfig,
    /// Built-in multiline input editor preferences.
    pub editor: EditorConfig,
    /// Command history and usage statistics.
    pub history: HistoryConfig,
    /// External editor used by "Open in editor" (SPEC 13). Not `editor`,
    /// which is the built-in input editor.
    pub external_editor: ExternalEditorConfig,
    /// File explorer in the sidebar (SPEC 13).
    pub files: FilesConfig,
    /// Built-in code editor and Files panel preferences (SPEC 18).
    pub code_editor: CodeEditorConfig,
    /// Diff view (SPEC 13).
    pub diff: DiffConfig,
    /// Saved session: restore at startup and safe close (SPEC 14).
    pub session: SessionConfig,
    /// Browser preview of local servers (SPEC 14).
    pub browser: BrowserConfig,
    /// Desktop notifications (SPEC 14).
    pub notifications: NotificationsConfig,
    /// New versions of xlr8 (v1.7.1).
    pub updates: UpdatesConfig,
    /// Source Control panel and AI commit messages (SPEC 17).
    pub source_control: SourceControlConfig,
    /// Markdown preview settings (SPEC 24).
    pub markdown: MarkdownConfig,
    /// Project tab: `.env` files and alerts (v1.10.0).
    pub project: ProjectConfig,
    /// GPU adapter and rendering preferences (SPEC 25).
    pub gpu: GpuConfig,
    /// Colors on top of the active theme (SPEC 27).
    pub appearance: AppearanceConfig,
    /// API client limits (SPEC 28).
    pub api: ApiConfig,
    /// SQL client limits (SPEC 37).
    pub sql: SqlConfig,
    /// Terminal access from the phone over Tailscale (SPEC 29).
    pub remote: RemoteConfig,
    /// SSH connections (SPEC 36).
    pub ssh: SshGlobal,
    /// Optional features (SPEC 42): `true` turns one on.
    pub extensions: ExtensionsConfig,
    /// Shortcut overrides: action → combination (`"ctrl+shift+c"`), `null`
    /// disables it. `windows`, `linux` and `macos` override the general map on
    /// their OS.
    pub keybindings: KeybindingsConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            font: FontConfig::default(),
            // One zoom step over the 0.18 look (font 16, scale 1.0): the
            // new zoom 0 (v0.19.0).
            ui_scale: 1.05,
            padding: 4.0,
            cursor: CursorConfig::default(),
            ui: UiConfig::default(),
            window: WindowConfig::default(),
            scrollback_lines: 10_000,
            theme: DEFAULT_THEME.to_owned(),
            default_profile: None,
            profiles: Vec::new(),
            ssh: SshGlobal::default(),
            behavior: BehaviorConfig::default(),
            layout: LayoutConfig::default(),
            blocks: BlocksConfig::default(),
            editor: EditorConfig::default(),
            history: HistoryConfig::default(),
            external_editor: ExternalEditorConfig::default(),
            files: FilesConfig::default(),
            code_editor: CodeEditorConfig::default(),
            diff: DiffConfig::default(),
            session: SessionConfig::default(),
            browser: BrowserConfig::default(),
            notifications: NotificationsConfig::default(),
            updates: UpdatesConfig::default(),
            source_control: SourceControlConfig::default(),
            markdown: MarkdownConfig::default(),
            project: ProjectConfig::default(),
            gpu: GpuConfig::default(),
            appearance: AppearanceConfig::default(),
            api: ApiConfig::default(),
            sql: SqlConfig::default(),
            remote: RemoteConfig::default(),
            extensions: ExtensionsConfig::default(),
            keybindings: KeybindingsConfig::default(),
        }
    }
}

/// Which optional features are on (SPEC 42).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct ExtensionsConfig {
    /// API client.
    pub api: bool,
    /// SQL client.
    pub sql: bool,
    /// Built-in browser and Live Preview.
    pub browser: bool,
    /// Terminals from the phone. Turning it on does not open the access: that is `remote.enabled`.
    pub remote: bool,
    /// SSH profiles, hosts and port forwarding.
    pub ssh: bool,
    /// Language servers of the code editor.
    pub language_servers: bool,
    /// Command-line linters and formatters.
    pub linters: bool,
    /// AI commit messages.
    pub ai_commit: bool,
    /// Text utilities of the command palette.
    pub utilities: bool,
}

impl ExtensionsConfig {
    pub fn slot(&mut self, id: ExtensionId) -> &mut bool {
        match id {
            ExtensionId::Api => &mut self.api,
            ExtensionId::Sql => &mut self.sql,
            ExtensionId::Browser => &mut self.browser,
            ExtensionId::Remote => &mut self.remote,
            ExtensionId::Ssh => &mut self.ssh,
            ExtensionId::LanguageServers => &mut self.language_servers,
            ExtensionId::Linters => &mut self.linters,
            ExtensionId::AiCommit => &mut self.ai_commit,
            ExtensionId::Utilities => &mut self.utilities,
        }
    }

    /// The ones that are on and this build has.
    pub fn on(mut self) -> ExtensionSet {
        ExtensionId::ALL
            .iter()
            .copied()
            .filter(|&id| *self.slot(id))
            .collect()
    }
}

/// Remote (SPEC 29). The server always listens on `127.0.0.1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct RemoteConfig {
    /// Serve the terminals to approved devices.
    pub enabled: bool,
    /// Port on 127.0.0.1. Never reachable from the network.
    #[cfg_attr(test, schemars(range(min = 1024, max = 65535)))]
    pub local_port: u16,
    /// Port of the Tailscale Serve route.
    #[cfg_attr(test, schemars(range(min = 1, max = 65535)))]
    pub https_port: u16,
    /// Let the phone publish a terminal's local server to the tailnet.
    pub share_ports: bool,
}

impl Default for RemoteConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            local_port: 47_710,
            https_port: 8443,
            share_ports: false,
        }
    }
}

/// API client limits (SPEC 28). Each endpoint can override the first four.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
pub struct ApiConfig {
    /// Seconds before a request is given up.
    #[cfg_attr(test, schemars(range(min = 1, max = 600)))]
    pub timeout_secs: u32,
    /// Megabytes of a response body kept; more is truncated.
    #[cfg_attr(test, schemars(range(min = 1, max = 1024)))]
    pub max_response_mb: u32,
    /// Follow redirects.
    pub follow_redirects: bool,
    /// Redirects followed at most.
    #[cfg_attr(test, schemars(range(min = 0, max = 50)))]
    pub max_redirects: u32,
    /// Responses kept per endpoint; 0 turns the history off.
    #[cfg_attr(test, schemars(range(min = 0, max = 200)))]
    pub history_per_endpoint: u32,
    /// Trust the operating system's certificates too.
    pub use_system_certs: bool,
}

impl Default for ApiConfig {
    fn default() -> Self {
        Self {
            timeout_secs: 60,
            max_response_mb: 50,
            follow_redirects: true,
            max_redirects: 10,
            history_per_endpoint: 20,
            use_system_certs: true,
        }
    }
}

/// SQL client limits (SPEC 37).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
pub struct SqlConfig {
    /// Rows of a result kept in memory; export has no limit.
    #[cfg_attr(test, schemars(range(min = 100, max = 1000000)))]
    pub max_rows: u32,
    /// Seconds before a query is cancelled; 0: no limit.
    #[cfg_attr(test, schemars(range(min = 0, max = 86400)))]
    pub query_timeout_secs: u32,
    /// Characters of a cell painted before it is cut.
    #[cfg_attr(test, schemars(range(min = 50, max = 100000)))]
    pub max_cell_chars: u32,
    /// Queries kept per connection; 0 turns the history off.
    #[cfg_attr(test, schemars(range(min = 0, max = 100000)))]
    pub history_limit: u32,
}

impl Default for SqlConfig {
    fn default() -> Self {
        Self {
            max_rows: 10_000,
            query_timeout_secs: 30,
            max_cell_chars: 500,
            history_limit: 1_000,
        }
    }
}

/// Terminal font.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct FontConfig {
    /// Installed font family; `null` uses the platform default (Cascadia
    /// Mono or Consolas on Windows, Menlo on macOS, monospace on Linux).
    pub family: Option<String>,
    /// Size in logical pixels.
    #[cfg_attr(test, schemars(range(min = 6.0, max = 72.0)))]
    pub size: f32,
    /// Line height as a multiple of the font size.
    #[cfg_attr(test, schemars(range(min = 1.0, max = 2.0)))]
    pub line_height: f32,
    /// Weight of regular text.
    #[cfg_attr(test, schemars(range(min = 100, max = 900)))]
    pub weight: u16,
    /// Weight of bold text.
    #[cfg_attr(test, schemars(range(min = 100, max = 900)))]
    pub bold_weight: u16,
    /// Draw box drawing, block, mosaic, Braille and Powerline characters in
    /// code, sized to the cell; `false` uses the font's glyphs.
    pub builtin_box_drawing: bool,
}

impl Default for FontConfig {
    fn default() -> Self {
        Self {
            family: None,
            size: 17.0,
            line_height: 1.3,
            weight: 400,
            bold_weight: 700,
            builtin_box_drawing: true,
        }
    }
}

/// A shell profile defined in `config.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct ProfileConfig {
    /// Profile name, unique without regard to case. Equal to a detected
    /// profile's name (`PowerShell`, `Git Bash`…), it replaces that profile.
    #[cfg_attr(test, schemars(length(min = 1)))]
    pub name: String,
    /// Executable: a name looked up in `PATH` or a full path. Required,
    /// except to hide a detected profile.
    #[serde(default)]
    pub command: Option<String>,
    /// Arguments. With arguments the profile runs without shell
    /// integration.
    #[serde(default)]
    pub args: Vec<String>,
    /// Environment variables to set; `null` removes the variable.
    #[serde(default)]
    pub env: BTreeMap<String, Option<String>>,
    /// Start directory; `null` is the home directory. `~` expands to it.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Icon name (stored; drawn from xlr8 0.8).
    #[serde(default)]
    pub icon: Option<String>,
    /// `auto` injects the xlr8 integration script into pwsh, powershell,
    /// bash, zsh and fish; `off` launches the shell as is.
    #[serde(default)]
    pub integration: IntegrationMode,
    /// Hide the profile from the list without deleting it.
    #[serde(default)]
    pub hidden: bool,
    /// Opens a host with the system's `ssh`; `command` and `args` are then
    /// ignored.
    #[serde(default)]
    pub ssh: Option<SshConfig>,
}

/// Shell integration of a profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum IntegrationMode {
    #[default]
    Auto,
    Off,
}

/// Default cursor style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct CursorConfig {
    /// Cursor shape.
    pub shape: CursorShapeConfig,
    /// Whether the cursor blinks.
    pub blink: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum CursorShapeConfig {
    #[default]
    Block,
    Beam,
    Underline,
}

/// Clipboard, paste and keyboard behavior.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct BehaviorConfig {
    /// Copy the selection to the clipboard when the mouse button is released.
    pub copy_on_select: bool,
    /// Ask before pasting text with several lines.
    pub paste_warn_multiline: bool,
    /// Which Option keys act as Meta/Alt (macOS only; ignored elsewhere).
    pub option_as_meta: OptionAsMeta,
    /// Characters that end a word on double-click selection.
    pub word_separators: String,
}

impl Default for BehaviorConfig {
    fn default() -> Self {
        Self {
            copy_on_select: true,
            paste_warn_multiline: true,
            option_as_meta: OptionAsMeta::None,
            word_separators: alacritty_terminal::term::SEMANTIC_ESCAPE_CHARS.to_owned(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum OptionAsMeta {
    #[default]
    None,
    Both,
    Left,
    Right,
}

/// Interface motion (SPEC 12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct UiConfig {
    /// Interface animations: "on", "reduced" (only short fades) or "off" (everything instant).
    pub animations: Animations,
    /// Animate wheel, page and block-to-block scrolling in pixels. New output never animates.
    pub smooth_scroll: bool,
    /// Slide the cursor to its new cell in the input editor and in classic mode.
    pub smooth_cursor: bool,
    /// Show live CPU, GPU and RAM usage of the app in the status bar.
    pub show_app_usage: bool,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            animations: Animations::On,
            smooth_scroll: true,
            smooth_cursor: false,
            show_app_usage: false,
        }
    }
}

/// How much the interface animates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Animations {
    #[default]
    On,
    Reduced,
    Off,
}

/// Main window (SPEC 12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct WindowConfig {
    /// Title bar: "custom" (xlr8's own, with the tabs in it) or "native" (the system's). Ignored on macOS.
    pub decorations: Decorations,
}

/// Who draws the window title bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Decorations {
    #[default]
    Custom,
    Native,
}

/// Session navigation layout mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum LayoutMode {
    Tabs,
    Sidebar,
    #[default]
    Both,
}

/// What a maximized session does when another of its windows is focused
/// (SPEC 27).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum MaximizeOnSwitch {
    #[default]
    Keep,
    Restore,
}

/// Edge of the window a side panel docks to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum PanelSide {
    #[default]
    Left,
    Right,
}

/// Default side of each side panel. Files and Changes are the two tabs of
/// the tools panel: it takes the side of the tab it opens on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct PanelSidesConfig {
    /// Side of the Sessions panel.
    pub sessions: PanelSide,
    /// Side of the tools panel when it opens on Files.
    pub files: PanelSide,
    /// Side of the tools panel when it opens on Changes.
    pub changes: PanelSide,
}

/// A piece of the status bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum StatusItem {
    Profile,
    Cwd,
    Branch,
    Activity,
}

impl StatusItem {
    pub const ALL: [StatusItem; 4] = [Self::Profile, Self::Cwd, Self::Branch, Self::Activity];

    /// Name in `config.json`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Profile => "profile",
            Self::Cwd => "cwd",
            Self::Branch => "branch",
            Self::Activity => "activity",
        }
    }
}

/// Status bar visibility and content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct StatusBarConfig {
    /// Show the status bar; hidden, the windows take its height.
    pub visible: bool,
    /// Pieces shown, in order: "profile" and "cwd" at the left; "branch" and
    /// "activity" at the right, the first one outermost.
    pub items: Vec<StatusItem>,
}

impl Default for StatusBarConfig {
    fn default() -> Self {
        Self {
            visible: true,
            items: StatusItem::ALL.to_vec(),
        }
    }
}

/// Gap range of the mosaic, logical pixels.
pub const MOSAIC_GAP_RANGE: (f32, f32) = (0.0, 16.0);

/// Look of the mosaic's windows.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct MosaicConfig {
    /// Space between the windows and around them, in logical pixels.
    #[cfg_attr(test, schemars(range(min = 0.0, max = 16.0)))]
    pub gap: f32,
    /// Show each window's header (title, maximize, detach, close).
    pub pane_headers: bool,
    /// Draw a border around the focused window.
    pub focus_border: bool,
}

impl Default for MosaicConfig {
    fn default() -> Self {
        Self {
            gap: 6.0,
            pane_headers: true,
            focus_border: true,
        }
    }
}

/// Tabs and sidebar layout preferences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct LayoutConfig {
    /// "both" (default), "tabs", or "sidebar".
    pub mode: LayoutMode,
    /// Initial sidebar width in logical pixels (clamped to 160.0..=480.0).
    #[cfg_attr(test, schemars(range(min = 160.0, max = 480.0)))]
    pub sidebar_width: f32,
    /// Whether the sidebar starts open (used in "both" and "sidebar" modes).
    pub sidebar_open: bool,
    /// Initial width of the tools panel (Files, Source Control, Project, API
    /// and Browser) in logical pixels.
    #[cfg_attr(test, schemars(range(min = 280.0, max = 1200.0)))]
    pub tools_width: f32,
    /// Size of what the Sessions panel shows, over the interface's.
    #[cfg_attr(test, schemars(range(min = 0.7, max = 1.6)))]
    pub sessions_zoom: f32,
    /// Size of what the tools panel shows, over the interface's.
    #[cfg_attr(test, schemars(range(min = 0.7, max = 1.6)))]
    pub tools_zoom: f32,
    /// Size of the content (terminals and files), over `font.size`.
    #[cfg_attr(test, schemars(range(min = 0.7, max = 1.6)))]
    pub content_zoom: f32,
    /// "keep" (default) keeps a maximized session maximized when another of
    /// its windows is focused or opened; "restore" goes back to the mosaic.
    pub maximize_on_switch: MaximizeOnSwitch,
    /// Default side of each side panel, used without a saved layout and by
    /// «Reset positions».
    pub panels: PanelSidesConfig,
    /// Status bar visibility and items.
    pub status_bar: StatusBarConfig,
    /// Mosaic gap, headers and focus border.
    pub mosaic: MosaicConfig,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            mode: LayoutMode::Both,
            sidebar_width: 240.0,
            sidebar_open: true,
            tools_width: 380.0,
            sessions_zoom: 1.0,
            tools_zoom: 1.0,
            content_zoom: 1.0,
            maximize_on_switch: MaximizeOnSwitch::Keep,
            panels: PanelSidesConfig::default(),
            status_bar: StatusBarConfig::default(),
            mosaic: MosaicConfig::default(),
        }
    }
}

/// Command blocks view preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct BlocksConfig {
    /// Enable command blocks and the built-in input editor for integrated shells.
    pub enabled: bool,
}

impl Default for BlocksConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// Built-in multiline input editor preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct EditorConfig {
    /// When true, Enter submits and Shift+Enter inserts a newline; false inverts both.
    pub submit_on_enter: bool,
    /// Maximum visible lines before the editor scrolls internally (clamped to 2..=32).
    #[cfg_attr(test, schemars(range(min = 2, max = 32)))]
    pub max_height_lines: usize,
    /// `"` and `'` close themselves in the input editor, and wrap the selection.
    pub auto_close_quotes: bool,
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            submit_on_enter: true,
            max_height_lines: 8,
            auto_close_quotes: true,
        }
    }
}

/// Command history and usage statistics (SPEC 09).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct HistoryConfig {
    /// Record successful commands and usage statistics.
    pub enabled: bool,
    /// Maximum stored history entries (clamped to 100..=100000).
    #[cfg_attr(test, schemars(range(min = 100, max = 100000)))]
    pub max_entries: usize,
}

impl Default for HistoryConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_entries: 10_000,
        }
    }
}

/// External editor used by "Open in editor" (SPEC 13).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct ExternalEditorConfig {
    /// "auto" (the first detected editor), an editor id ("vscode", "cursor",
    /// "zed", "sublime", "jetbrains:idea", "nvim", "vim", "helix"…) or
    /// "custom" (uses `custom`).
    pub preferred: String,
    /// The editor used when `preferred` is "custom".
    pub custom: Option<CustomEditor>,
}

impl Default for ExternalEditorConfig {
    fn default() -> Self {
        Self {
            preferred: "auto".to_owned(),
            custom: None,
        }
    }
}

/// A user-defined editor: a program and argument lists, run without a shell.
/// `{path}` and `{line}` in the arguments are replaced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct CustomEditor {
    /// Executable: a full path or a name looked up in `PATH`.
    pub program: PathBuf,
    /// Arguments to open a folder.
    pub args_folder: Vec<String>,
    /// Arguments to open a file.
    pub args_file: Vec<String>,
    /// Arguments to open a file at a line.
    pub args_line: Vec<String>,
    /// Runs inside the terminal: opened in a new xlr8 tab.
    pub terminal: bool,
}

impl Default for CustomEditor {
    fn default() -> Self {
        let path = vec!["{path}".to_owned()];
        Self {
            program: PathBuf::new(),
            args_folder: path.clone(),
            args_file: path.clone(),
            args_line: path,
            terminal: false,
        }
    }
}

/// File explorer in the sidebar (SPEC 13).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct FilesConfig {
    /// Show files and folders whose name starts with a dot.
    pub show_hidden: bool,
    /// Hide what `.gitignore`, `.ignore` and the git excludes list.
    pub respect_gitignore: bool,
}

impl Default for FilesConfig {
    fn default() -> Self {
        Self {
            show_hidden: true,
            respect_gitignore: true,
        }
    }
}

/// Built-in code editor and Files panel preferences (SPEC 18).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct CodeEditorConfig {
    /// Code theme of the editor and the diffs: "xlr8" (follows the app
    /// theme), "One", "GitHub", "Tokyo Night", "Catppuccin" or the name of a
    /// file in `code-themes/`.
    pub theme: String,
    /// Editor font size in logical pixels; `null` is the terminal's size
    /// minus 2, at least 9.
    #[cfg_attr(test, schemars(range(min = 8.0, max = 32.0)))]
    pub font_size: Option<f32>,
    /// Editor line height as a multiple of its font size.
    #[cfg_attr(test, schemars(range(min = 1.0, max = 2.0)))]
    pub line_height: f32,
    /// Draw a vertical guide per indentation level.
    pub indent_guides: bool,
    /// Wrap long lines to the window instead of scrolling sideways (`Alt+Z`).
    pub word_wrap: bool,
    /// Mark the bracket next to the cursor and its partner.
    pub bracket_matching: bool,
    /// Offer folding of blocks, sections and indented lines.
    pub folding: bool,
    /// Tab stop width in spaces (clamped to 1..=8).
    #[cfg_attr(test, schemars(range(min = 1, max = 8)))]
    pub tab_size: u8,
    /// Insert spaces when pressing Tab; `false` inserts a literal tab character.
    pub insert_spaces: bool,
    /// Automatically insert matching closing brackets and quotes while typing.
    pub auto_close_brackets: bool,
    /// Add the closing tag while typing HTML, Astro, JSX and MDX.
    pub auto_close_tags: bool,
    /// Show a swatch before each color written in the code.
    pub color_swatches: bool,
    /// Automatically save modified files after typing pauses.
    pub auto_save: bool,
    /// Milliseconds to wait after the last edit before auto-saving (clamped to 300..=10000).
    #[cfg_attr(test, schemars(range(min = 300, max = 10_000)))]
    pub auto_save_delay_ms: u32,
    /// Remove trailing spaces and tabs from every line when saving.
    pub trim_trailing_whitespace: bool,
    /// Ask for confirmation before moving files or folders to the system trash.
    pub confirm_trash: bool,
    /// Run in-process syntax validation (JSON/JSONC, TOML, YAML, unclosed brackets) while typing.
    pub local_validation: bool,
    /// Run the detected external CLI linter automatically when saving a file.
    pub lint_on_save: bool,
    /// Format the document automatically before writing it to disk on save.
    pub format_on_save: bool,
    /// Show the problem of each line after its text, and tint the line.
    pub inline_diagnostics: bool,
    /// Suggest identifiers from the current file while typing.
    pub word_completions: bool,
    /// Custom CLI linter overrides keyed by file extension or language name.
    pub linters: BTreeMap<String, CustomLinterConfig>,
    /// Custom stdin/stdout formatter overrides keyed by file extension or language name.
    pub formatters: BTreeMap<String, CustomFormatterConfig>,
    /// Per-language code snippets configuration (SPEC 26).
    pub snippets: SnippetsConfig,
    /// Multi-language LSP client configuration (SPEC 26).
    pub lsp: LspConfig,
}

/// Range of `code_editor.lsp.idle_timeout_secs`.
pub const LSP_IDLE_TIMEOUT_RANGE: (u64, u64) = (10, 3_600);
/// Range of `code_editor.lsp.max_servers`.
pub const LSP_MAX_SERVERS_RANGE: (u64, u64) = (1, 16);
/// Range of `code_editor.lsp.max_file_size_kb`.
pub const LSP_MAX_FILE_SIZE_KB_RANGE: (u64, u64) = (64, 16_384);

/// Multi-language LSP client settings (`code_editor.lsp`, SPEC 26).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct LspConfig {
    /// Enable lazy Language Server Protocol integration in the code editor.
    pub enabled: bool,
    /// Seconds to wait after closing the last file of a server before shutting it down.
    #[cfg_attr(test, schemars(range(min = 10, max = 3600)))]
    pub idle_timeout_secs: u32,
    /// Maximum number of concurrent LSP server processes (LRU eviction).
    #[cfg_attr(test, schemars(range(min = 1, max = 16)))]
    pub max_servers: u8,
    /// Maximum file size in KiB synced to an LSP server (larger files stay local-only).
    #[cfg_attr(test, schemars(range(min = 64, max = 16384)))]
    pub max_file_size_kb: u32,
    /// Show hover type/documentation tooltips on pointer pause or Ctrl+K Ctrl+I.
    pub hover: bool,
    /// Show function parameter hints while typing `(` or `,`.
    pub signature_help: bool,
    /// Skip redundant CLI type-checkers (`tsc`, `cargo check`) when the matching LSP is Ready.
    pub suppress_redundant_cli_linters: bool,
    /// Per-language overrides and custom LSP servers keyed by language/server ID.
    pub servers: BTreeMap<String, LspServerConfig>,
}

impl Default for LspConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            idle_timeout_secs: 60,
            max_servers: 4,
            max_file_size_kb: 1024,
            hover: true,
            signature_help: true,
            suppress_redundant_cli_linters: true,
            servers: BTreeMap::new(),
        }
    }
}

/// Per-server override or custom LSP server definition (`code_editor.lsp.servers.<id>`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct LspServerConfig {
    /// Set `true` to disable a built-in or custom server.
    pub disabled: bool,
    /// Executable name or path (overrides built-in binary when set).
    pub command: Option<String>,
    /// Command-line arguments (e.g. `["--stdio"]`).
    pub args: Vec<String>,
    /// File extensions handled by a custom server (without leading dot, e.g. `["vue"]`).
    pub extensions: Vec<String>,
    /// Project root marker filenames (e.g. `["package.json", "tsconfig.json"]`).
    pub root_markers: Vec<String>,
    /// Optional LSP `initializationOptions` JSON object passed during `initialize`.
    pub initialization_options: Option<Value>,
}

/// Per-language code snippets settings (`code_editor.snippets`, SPEC 26).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct SnippetsConfig {
    /// Enable per-language code snippets in the completion popup.
    pub enabled: bool,
    /// Custom or overridden snippets keyed by language ID (e.g. `"html"`, `"typescript"`, `"*"`).
    pub by_language: BTreeMap<String, Vec<crate::files::snippets::UserSnippet>>,
}

impl Default for SnippetsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            by_language: BTreeMap::new(),
        }
    }
}

/// Range of `code_editor.font_size`.
pub const CODE_EDITOR_FONT_SIZE_RANGE: (f32, f32) = (8.0, 32.0);
/// Stands in for an out of type `code_editor.font_size` while reading it.
const CODE_EDITOR_DEFAULT_FONT_SIZE: f32 = 12.0;

impl CodeEditorConfig {
    /// The editor's font size in logical pixels, before zoom, when the
    /// terminal's is `terminal`.
    pub fn font_px(&self, terminal: f32) -> f32 {
        self.font_size.unwrap_or_else(|| (terminal - 2.0).max(9.0))
    }
}

impl Default for CodeEditorConfig {
    fn default() -> Self {
        Self {
            theme: code_theme::DEFAULT_CODE_THEME.to_owned(),
            font_size: None,
            line_height: 1.5,
            indent_guides: true,
            word_wrap: false,
            bracket_matching: true,
            folding: true,
            tab_size: 4,
            insert_spaces: true,
            auto_close_brackets: true,
            auto_close_tags: true,
            color_swatches: true,
            auto_save: false,
            auto_save_delay_ms: 1000,
            trim_trailing_whitespace: false,
            confirm_trash: true,
            local_validation: true,
            lint_on_save: true,
            inline_diagnostics: true,
            format_on_save: false,
            word_completions: true,
            linters: BTreeMap::new(),
            formatters: BTreeMap::new(),
            snippets: SnippetsConfig::default(),
            lsp: LspConfig::default(),
        }
    }
}

/// GPU adapter power preference (SPEC 25).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum GpuPowerPreference {
    #[default]
    LowPower,
    HighPerformance,
}

/// GPU adapter and rendering preferences (SPEC 25).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct GpuConfig {
    /// Preferred GPU adapter (`"low_power"` or `"high_performance"`; restart required).
    pub power_preference: GpuPowerPreference,
}

/// Project tab of the tools panel (v1.10.0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct ProjectConfig {
    /// Start with "Wrap in quotes" on when adding a value to a `.env`.
    pub env_quotes: bool,
    /// Open `.env` files with their values hidden (`Ctrl+V` shows them).
    pub hide_env_values: bool,
    /// Check the project for exposed secrets and other problems.
    pub alerts: bool,
}

impl Default for ProjectConfig {
    fn default() -> Self {
        Self {
            env_quotes: true,
            hide_env_values: true,
            alerts: true,
        }
    }
}

/// Markdown preview settings (SPEC 24).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct MarkdownConfig {
    /// Load remote `http(s)` images when they scroll near the viewport.
    /// When `false`, remote images render as links and no network requests are made.
    pub remote_images: bool,
    /// Render `mermaid` fenced blocks as diagrams in pure Rust.
    pub mermaid: bool,
}

impl Default for MarkdownConfig {
    fn default() -> Self {
        Self {
            remote_images: true,
            mermaid: true,
        }
    }
}

/// Diff view (SPEC 13).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct DiffConfig {
    /// "auto" (side by side when the view is at least 160 columns wide,
    /// inline otherwise), "inline" or "side_by_side".
    pub default_view: DiffDefaultView,
}

/// Starting layout of the diff view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum DiffDefaultView {
    #[default]
    Auto,
    Inline,
    SideBySide,
}

/// Saved session (SPEC 14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct SessionConfig {
    /// Reopen the saved tabs, their folders and their output at startup.
    /// The session is saved either way.
    pub restore: bool,
    /// Output lines saved per tab (clamped to 0..=50000); 0 saves the tabs
    /// and folders without their output.
    #[cfg_attr(test, schemars(range(min = 0, max = 50000)))]
    pub max_lines_per_tab: u32,
    /// Longest wait, in seconds, before saving while output keeps coming
    /// (clamped to 2..=60).
    #[cfg_attr(test, schemars(range(min = 2, max = 60)))]
    pub max_save_delay_secs: u32,
    /// Ask before closing: "never", "running" (only with running commands)
    /// or "always".
    pub confirm_close: ConfirmClose,
    /// Milliseconds a running command gets after Ctrl+C before it is killed
    /// on close (clamped to 500..=10000).
    #[cfg_attr(test, schemars(range(min = 500, max = 10000)))]
    pub close_timeout_ms: u32,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            restore: true,
            max_lines_per_tab: 5_000,
            max_save_delay_secs: 10,
            confirm_close: ConfirmClose::Never,
            close_timeout_ms: 1_500,
        }
    }
}

/// When closing the window or a tab asks first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ConfirmClose {
    #[default]
    Never,
    Running,
    Always,
}

/// Default `browser.search_url`: `%s` is replaced by the typed text.
pub const DEFAULT_SEARCH_URL: &str = "https://duckduckgo.com/?q=%s";

/// The embedded browser and the local server detection (SPEC 14).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct BrowserConfig {
    /// Detect local server URLs (localhost, 127.0.0.1, 0.0.0.0, [::1]) in
    /// the output for the Browser button.
    pub detect_ports: bool,
    /// Open pages in xlr8's browser panel (docked on the right or
    /// floating); off uses the system browser.
    pub embedded: bool,
    /// Open the browser panel when a server of the active tab starts
    /// listening and the panel shows nothing.
    pub open_on_detect: bool,
    /// Reload the page when its local server prints its URL again and
    /// listens (a restart).
    pub reload_on_restart: bool,
    /// Count the page's console errors and warnings in the toolbar.
    pub capture_console: bool,
    /// Search URL for text that is not an address; `%s` is the query.
    pub search_url: String,
}

impl Default for BrowserConfig {
    fn default() -> Self {
        Self {
            detect_ports: true,
            embedded: true,
            open_on_detect: false,
            reload_on_restart: true,
            capture_console: true,
            search_url: DEFAULT_SEARCH_URL.to_owned(),
        }
    }
}

/// New versions of xlr8 (v1.7.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct UpdatesConfig {
    /// Ask GitHub for a newer release a few seconds after starting and then
    /// every six hours.
    pub check: bool,
}

impl Default for UpdatesConfig {
    fn default() -> Self {
        Self { check: true }
    }
}

/// Desktop notifications (SPEC 14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct NotificationsConfig {
    /// Notify about events of tabs that are not visible.
    pub enabled: bool,
    /// Accept notifications sent by programs (OSC 9 and OSC 777).
    pub osc: bool,
    /// Notify when a command that ran at least this many seconds finishes
    /// (clamped to 0..=3600); 0 turns it off.
    #[cfg_attr(test, schemars(range(min = 0, max = 3600)))]
    pub long_command_secs: u32,
}

impl Default for NotificationsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            osc: true,
            long_command_secs: 10,
        }
    }
}

/// Source Control panel (SPEC 17).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct SourceControlConfig {
    /// Minutes between automatic fetches while the window is focused
    /// (clamped to 0..=1440); 0 turns it off.
    #[cfg_attr(test, schemars(range(min = 0, max = 1440)))]
    pub auto_fetch_minutes: u32,
    /// Ask before discarding changes.
    pub confirm_discard: bool,
    /// Committing with nothing staged: "ask", "always" (stage everything and
    /// commit) or "never" (show an error).
    pub smart_commit: SmartCommit,
    /// Commits loaded per page in the Graph section (clamped to 50..=2000).
    #[cfg_attr(test, schemars(range(min = 50, max = 2000)))]
    pub graph_page_size: u32,
    /// AI commit messages through OpenRouter. The API key lives in the OS
    /// keyring (or `OPENROUTER_API_KEY`), never here.
    pub ai: AiConfig,
}

impl Default for SourceControlConfig {
    fn default() -> Self {
        Self {
            auto_fetch_minutes: 0,
            confirm_discard: true,
            smart_commit: SmartCommit::Ask,
            graph_page_size: 200,
            ai: AiConfig::default(),
        }
    }
}

/// What Commit does when nothing is staged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SmartCommit {
    #[default]
    Ask,
    Always,
    Never,
}

/// AI commit message generation (SPEC 17).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(test, schemars(deny_unknown_fields))]
pub struct AiConfig {
    /// OpenRouter model id (`"vendor/model"`); empty disables the button.
    pub model: String,
    /// Largest diff sent, in KB (clamped to 4..=512); a longer diff is cut
    /// and the full file list is added.
    #[cfg_attr(test, schemars(range(min = 4, max = 512)))]
    pub max_diff_kb: u32,
    /// Recent commit subjects sent as a style guide (clamped to 0..=50).
    #[cfg_attr(test, schemars(range(min = 0, max = 50)))]
    pub recent_commits: u32,
    /// System prompt; `null` uses the bundled one.
    pub system_prompt: Option<String>,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            model: String::new(),
            max_diff_kb: 60,
            recent_commits: 10,
            system_prompt: None,
        }
    }
}

/// `"keybindings": { "copy": "ctrl+shift+c", "open_search": null,
///                   "macos": { "copy": "cmd+c" } }`
///
/// Only overrides of the SPEC 03 defaults are stored. The OS sections win over
/// the general map on their OS; `null` disables a shortcut. Action names and
/// combos are validated when the `Keymap` is built.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(JsonSchema))]
#[serde(default)]
#[cfg_attr(
    test,
    schemars(
        description = "Shortcut overrides: action → combination (\"ctrl+shift+c\"), null disables it."
    )
)]
pub struct KeybindingsConfig {
    #[serde(flatten)]
    pub all: BTreeMap<String, Option<String>>,
    /// Overrides used only on Windows.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub windows: BTreeMap<String, Option<String>>,
    /// Overrides used only on Linux.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub linux: BTreeMap<String, Option<String>>,
    /// Overrides used only on macOS.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub macos: BTreeMap<String, Option<String>>,
}

/// Non-fatal parse problem: JSON path of the field and what was done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigWarning {
    pub path: String,
    pub message: String,
}

impl ConfigWarning {
    pub fn new(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for ConfigWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.path.is_empty() {
            f.write_str(&self.message)
        } else {
            write!(f, "{}: {}", self.path, self.message)
        }
    }
}

/// Everything the app applies: config, resolved theme and shortcuts.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub config: Config,
    pub theme: Theme,
    pub keymap: Keymap,
}

impl Default for Settings {
    fn default() -> Self {
        let config = Config::default();
        let keymap = Keymap::from_config(
            &config.keybindings,
            Platform::current(),
            config.extensions.on(),
            &mut Vec::new(),
        );
        Self {
            config,
            theme: Theme::base(Variant::Dark),
            keymap,
        }
    }
}

/// Synchronous startup read: `config.json` and the active theme, before the
/// first frame. Never fails: a missing file means defaults, and a broken one
/// means defaults plus a warning. Without `config.json` and `themes/` it
/// costs two failed opens.
pub fn load_startup(paths: Option<&Paths>) -> (Settings, Vec<ConfigWarning>) {
    let Some(paths) = paths else {
        let mut warnings = Vec::new();
        let settings = resolve(Config::default(), None, &mut warnings);
        return (settings, warnings);
    };
    load(paths).unwrap_or_else(|err| {
        let mut warnings = vec![ConfigWarning::new("", format!("{err}; using the defaults"))];
        let settings = resolve(Config::default(), Some(&paths.themes_dir()), &mut warnings);
        (settings, warnings)
    })
}

/// Full read (watcher, import): `config.json` (defaults when missing), the
/// active theme and the shortcuts. `Err` only for a syntax or I/O error in
/// `config.json`; everything else is a warning.
pub fn load(paths: &Paths) -> Result<(Settings, Vec<ConfigWarning>), ConfigError> {
    let mut warnings = Vec::new();
    let config = read_config(&paths.config_file(), &mut warnings)?.unwrap_or_default();
    let settings = resolve(config, Some(&paths.themes_dir()), &mut warnings);
    Ok((settings, warnings))
}

/// Resolves the theme and shortcuts of `config`.
fn resolve(
    config: Config,
    themes_dir: Option<&Path>,
    warnings: &mut Vec<ConfigWarning>,
) -> Settings {
    let mut theme = theme::resolve(&config.theme, themes_dir, warnings);
    config.appearance.apply(&mut theme);
    let keymap = Keymap::from_config(
        &config.keybindings,
        Platform::current(),
        config.extensions.on(),
        warnings,
    );
    Settings {
        config,
        theme,
        keymap,
    }
}

/// Reads and parses `file`: `Ok(None)` when it does not exist.
fn read_config(
    file: &Path,
    warnings: &mut Vec<ConfigWarning>,
) -> Result<Option<Config>, ConfigError> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(ConfigError::Io(file.to_path_buf(), err)),
    };
    parse_config(&text, warnings)
        .map(Some)
        .map_err(|err| ConfigError::syntax(file.to_path_buf(), &err))
}

/// Fatal error reading a settings file: the previous settings stay.
#[derive(Debug)]
pub enum ConfigError {
    Io(PathBuf, std::io::Error),
    Syntax {
        file: PathBuf,
        line: usize,
        column: usize,
        message: String,
    },
}

impl ConfigError {
    /// Syntax error of `file` from a `serde_json` error.
    pub fn syntax(file: PathBuf, err: &serde_json::Error) -> Self {
        let text = err.to_string();
        // serde_json appends " at line L column C"; line and column are kept
        // as fields instead.
        let message = match text.rfind(" at line ") {
            Some(i) => text[..i].to_owned(),
            None => text,
        };
        Self::Syntax {
            file,
            line: err.line(),
            column: err.column(),
            message,
        }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(path, err) => write!(f, "{}: {err}", path.display()),
            Self::Syntax {
                file,
                line,
                column,
                message,
            } => {
                let name = file
                    .file_name()
                    .unwrap_or(file.as_os_str())
                    .to_string_lossy();
                write!(f, "{name}: line {line}, column {column}: {message}")
            }
        }
    }
}

impl std::error::Error for ConfigError {}

/// Tolerant parse of `config.json`: strict syntax, fields one by one.
pub fn parse_config(
    text: &str,
    warnings: &mut Vec<ConfigWarning>,
) -> Result<Config, serde_json::Error> {
    let value: Value = serde_json::from_str(text)?;
    let value = migrate_config(value, warnings);
    let Some(root) = value.as_object() else {
        warnings.push(ConfigWarning::new(
            "",
            format!("expected an object, found {}; using defaults", kind(&value)),
        ));
        return Ok(Config::default());
    };
    let d = Config::default();
    let mut r = Reader { warnings };
    r.unknown_keys(root, "", CONFIG_KEYS);

    let font = match r.section(root, "font", "") {
        Some(obj) => {
            let p = "font";
            r.unknown_keys(
                obj,
                p,
                &[
                    "family",
                    "size",
                    "line_height",
                    "weight",
                    "bold_weight",
                    "builtin_box_drawing",
                ],
            );
            FontConfig {
                family: r.opt_string(obj, "family", p, d.font.family.clone()),
                size: r.float(obj, "size", p, d.font.size, FONT_SIZE_RANGE),
                line_height: r.float(obj, "line_height", p, d.font.line_height, LINE_HEIGHT_RANGE),
                weight: r.int(obj, "weight", p, d.font.weight.into(), WEIGHT_RANGE) as u16,
                bold_weight: r.int(
                    obj,
                    "bold_weight",
                    p,
                    d.font.bold_weight.into(),
                    WEIGHT_RANGE,
                ) as u16,
                builtin_box_drawing: r.boolean(
                    obj,
                    "builtin_box_drawing",
                    p,
                    d.font.builtin_box_drawing,
                ),
            }
        }
        None => d.font.clone(),
    };

    let cursor = match r.section(root, "cursor", "") {
        Some(obj) => {
            let p = "cursor";
            r.unknown_keys(obj, p, &["shape", "blink"]);
            CursorConfig {
                shape: r.choice(
                    obj,
                    "shape",
                    p,
                    d.cursor.shape,
                    &[
                        ("block", CursorShapeConfig::Block),
                        ("beam", CursorShapeConfig::Beam),
                        ("underline", CursorShapeConfig::Underline),
                    ],
                ),
                blink: r.boolean(obj, "blink", p, d.cursor.blink),
            }
        }
        None => d.cursor,
    };

    let behavior = match r.section(root, "behavior", "") {
        Some(obj) => {
            let p = "behavior";
            r.unknown_keys(
                obj,
                p,
                &[
                    "copy_on_select",
                    "paste_warn_multiline",
                    "option_as_meta",
                    "word_separators",
                ],
            );
            BehaviorConfig {
                copy_on_select: r.boolean(obj, "copy_on_select", p, d.behavior.copy_on_select),
                paste_warn_multiline: r.boolean(
                    obj,
                    "paste_warn_multiline",
                    p,
                    d.behavior.paste_warn_multiline,
                ),
                option_as_meta: r.choice(
                    obj,
                    "option_as_meta",
                    p,
                    d.behavior.option_as_meta,
                    &[
                        ("none", OptionAsMeta::None),
                        ("both", OptionAsMeta::Both),
                        ("left", OptionAsMeta::Left),
                        ("right", OptionAsMeta::Right),
                    ],
                ),
                word_separators: r.string(
                    obj,
                    "word_separators",
                    p,
                    d.behavior.word_separators.clone(),
                ),
            }
        }
        None => d.behavior.clone(),
    };

    let layout = match r.section(root, "layout", "") {
        Some(obj) => {
            let p = "layout";
            r.unknown_keys(
                obj,
                p,
                &[
                    "mode",
                    "sidebar_width",
                    "sidebar_open",
                    "tools_width",
                    "sessions_zoom",
                    "tools_zoom",
                    "content_zoom",
                    "maximize_on_switch",
                    "panels",
                    "status_bar",
                    "mosaic",
                ],
            );
            LayoutConfig {
                mode: r.choice(
                    obj,
                    "mode",
                    p,
                    d.layout.mode,
                    &[
                        ("both", LayoutMode::Both),
                        ("tabs", LayoutMode::Tabs),
                        ("sidebar", LayoutMode::Sidebar),
                    ],
                ),
                sidebar_width: r.float(
                    obj,
                    "sidebar_width",
                    p,
                    d.layout.sidebar_width,
                    SIDEBAR_WIDTH_RANGE,
                ),
                sidebar_open: r.boolean(obj, "sidebar_open", p, d.layout.sidebar_open),
                tools_width: r.float(
                    obj,
                    "tools_width",
                    p,
                    d.layout.tools_width,
                    TOOLS_WIDTH_RANGE,
                ),
                sessions_zoom: r.float(
                    obj,
                    "sessions_zoom",
                    p,
                    d.layout.sessions_zoom,
                    AREA_ZOOM_RANGE,
                ),
                tools_zoom: r.float(obj, "tools_zoom", p, d.layout.tools_zoom, AREA_ZOOM_RANGE),
                content_zoom: r.float(
                    obj,
                    "content_zoom",
                    p,
                    d.layout.content_zoom,
                    AREA_ZOOM_RANGE,
                ),
                maximize_on_switch: r.choice(
                    obj,
                    "maximize_on_switch",
                    p,
                    d.layout.maximize_on_switch,
                    &[
                        ("keep", MaximizeOnSwitch::Keep),
                        ("restore", MaximizeOnSwitch::Restore),
                    ],
                ),
                panels: r.panel_sides(obj),
                status_bar: r.status_bar(obj),
                mosaic: r.mosaic_style(obj),
            }
        }
        None => d.layout.clone(),
    };

    let ui = match r.section(root, "ui", "") {
        Some(obj) => {
            let p = "ui";
            r.unknown_keys(
                obj,
                p,
                &[
                    "animations",
                    "smooth_scroll",
                    "smooth_cursor",
                    "show_app_usage",
                ],
            );
            UiConfig {
                animations: r.choice(
                    obj,
                    "animations",
                    p,
                    d.ui.animations,
                    &[
                        ("on", Animations::On),
                        ("reduced", Animations::Reduced),
                        ("off", Animations::Off),
                    ],
                ),
                smooth_scroll: r.boolean(obj, "smooth_scroll", p, d.ui.smooth_scroll),
                smooth_cursor: r.boolean(obj, "smooth_cursor", p, d.ui.smooth_cursor),
                show_app_usage: r.boolean(obj, "show_app_usage", p, d.ui.show_app_usage),
            }
        }
        None => d.ui,
    };

    let window = match r.section(root, "window", "") {
        Some(obj) => {
            let p = "window";
            r.unknown_keys(obj, p, &["decorations"]);
            WindowConfig {
                decorations: r.choice(
                    obj,
                    "decorations",
                    p,
                    d.window.decorations,
                    &[
                        ("custom", Decorations::Custom),
                        ("native", Decorations::Native),
                    ],
                ),
            }
        }
        None => d.window,
    };

    let blocks = match r.section(root, "blocks", "") {
        Some(obj) => {
            let p = "blocks";
            r.unknown_keys(obj, p, &["enabled"]);
            BlocksConfig {
                enabled: r.boolean(obj, "enabled", p, d.blocks.enabled),
            }
        }
        None => d.blocks.clone(),
    };

    let editor = match r.section(root, "editor", "") {
        Some(obj) => {
            let p = "editor";
            r.unknown_keys(
                obj,
                p,
                &["submit_on_enter", "max_height_lines", "auto_close_quotes"],
            );
            EditorConfig {
                submit_on_enter: r.boolean(obj, "submit_on_enter", p, d.editor.submit_on_enter),
                max_height_lines: r.int(
                    obj,
                    "max_height_lines",
                    p,
                    d.editor.max_height_lines as u64,
                    EDITOR_MAX_HEIGHT_RANGE,
                ) as usize,
                auto_close_quotes: r.boolean(
                    obj,
                    "auto_close_quotes",
                    p,
                    d.editor.auto_close_quotes,
                ),
            }
        }
        None => d.editor.clone(),
    };

    let history = match r.section(root, "history", "") {
        Some(obj) => {
            let p = "history";
            r.unknown_keys(obj, p, &["enabled", "max_entries"]);
            HistoryConfig {
                enabled: r.boolean(obj, "enabled", p, d.history.enabled),
                max_entries: r.int(
                    obj,
                    "max_entries",
                    p,
                    d.history.max_entries as u64,
                    HISTORY_MAX_ENTRIES_RANGE,
                ) as usize,
            }
        }
        None => d.history.clone(),
    };

    let external_editor = match r.section(root, "external_editor", "") {
        Some(obj) => r.external_editor(obj),
        None => d.external_editor.clone(),
    };

    let files = match r.section(root, "files", "") {
        Some(obj) => {
            let p = "files";
            r.unknown_keys(obj, p, &["show_hidden", "respect_gitignore"]);
            FilesConfig {
                show_hidden: r.boolean(obj, "show_hidden", p, d.files.show_hidden),
                respect_gitignore: r.boolean(
                    obj,
                    "respect_gitignore",
                    p,
                    d.files.respect_gitignore,
                ),
            }
        }
        None => d.files,
    };

    let code_editor = match r.section(root, "code_editor", "") {
        Some(obj) => {
            let p = "code_editor";
            r.unknown_keys(
                obj,
                p,
                &[
                    "theme",
                    "font_size",
                    "line_height",
                    "indent_guides",
                    "word_wrap",
                    "bracket_matching",
                    "folding",
                    "tab_size",
                    "insert_spaces",
                    "auto_close_brackets",
                    "auto_close_tags",
                    "color_swatches",
                    "auto_save",
                    "auto_save_delay_ms",
                    "trim_trailing_whitespace",
                    "confirm_trash",
                    "local_validation",
                    "lint_on_save",
                    "inline_diagnostics",
                    "format_on_save",
                    "word_completions",
                    "linters",
                    "formatters",
                    "snippets",
                    "lsp",
                ],
            );
            CodeEditorConfig {
                theme: r.string(obj, "theme", p, d.code_editor.theme),
                font_size: match obj.get("font_size") {
                    None | Some(Value::Null) => None,
                    Some(v) if v.is_number() => Some(r.float(
                        obj,
                        "font_size",
                        p,
                        CODE_EDITOR_DEFAULT_FONT_SIZE,
                        CODE_EDITOR_FONT_SIZE_RANGE,
                    )),
                    Some(v) => {
                        r.warn(
                            join(p, "font_size"),
                            format!("expected a number or null, found {}; using null", kind(v)),
                        );
                        None
                    }
                },
                line_height: r.float(
                    obj,
                    "line_height",
                    p,
                    d.code_editor.line_height,
                    LINE_HEIGHT_RANGE,
                ),
                indent_guides: r.boolean(obj, "indent_guides", p, d.code_editor.indent_guides),
                word_wrap: r.boolean(obj, "word_wrap", p, d.code_editor.word_wrap),
                inline_diagnostics: r.boolean(
                    obj,
                    "inline_diagnostics",
                    p,
                    d.code_editor.inline_diagnostics,
                ),
                bracket_matching: r.boolean(
                    obj,
                    "bracket_matching",
                    p,
                    d.code_editor.bracket_matching,
                ),
                folding: r.boolean(obj, "folding", p, d.code_editor.folding),
                tab_size: r.int(
                    obj,
                    "tab_size",
                    p,
                    d.code_editor.tab_size.into(),
                    CODE_EDITOR_TAB_SIZE_RANGE,
                ) as u8,
                insert_spaces: r.boolean(obj, "insert_spaces", p, d.code_editor.insert_spaces),
                auto_close_brackets: r.boolean(
                    obj,
                    "auto_close_brackets",
                    p,
                    d.code_editor.auto_close_brackets,
                ),
                auto_close_tags: r.boolean(
                    obj,
                    "auto_close_tags",
                    p,
                    d.code_editor.auto_close_tags,
                ),
                color_swatches: r.boolean(obj, "color_swatches", p, d.code_editor.color_swatches),
                auto_save: r.boolean(obj, "auto_save", p, d.code_editor.auto_save),
                auto_save_delay_ms: r.int(
                    obj,
                    "auto_save_delay_ms",
                    p,
                    d.code_editor.auto_save_delay_ms.into(),
                    CODE_EDITOR_AUTO_SAVE_DELAY_RANGE,
                ) as u32,
                trim_trailing_whitespace: r.boolean(
                    obj,
                    "trim_trailing_whitespace",
                    p,
                    d.code_editor.trim_trailing_whitespace,
                ),
                confirm_trash: r.boolean(obj, "confirm_trash", p, d.code_editor.confirm_trash),
                local_validation: r.boolean(
                    obj,
                    "local_validation",
                    p,
                    d.code_editor.local_validation,
                ),
                lint_on_save: r.boolean(obj, "lint_on_save", p, d.code_editor.lint_on_save),
                format_on_save: r.boolean(obj, "format_on_save", p, d.code_editor.format_on_save),
                word_completions: r.boolean(
                    obj,
                    "word_completions",
                    p,
                    d.code_editor.word_completions,
                ),
                linters: parse_custom_linters(&mut r, obj),
                formatters: parse_custom_formatters(&mut r, obj),
                snippets: parse_snippets_config(&mut r, obj),
                lsp: parse_lsp_config(&mut r, obj),
            }
        }
        None => d.code_editor,
    };

    let remote = match r.section(root, "remote", "") {
        Some(obj) => {
            let p = "remote";
            r.unknown_keys(
                obj,
                p,
                &["enabled", "local_port", "https_port", "share_ports"],
            );
            let dr = d.remote;
            RemoteConfig {
                enabled: r.boolean(obj, "enabled", p, dr.enabled),
                local_port: r.int(
                    obj,
                    "local_port",
                    p,
                    dr.local_port.into(),
                    REMOTE_LOCAL_PORT_RANGE,
                ) as u16,
                https_port: r.int(
                    obj,
                    "https_port",
                    p,
                    dr.https_port.into(),
                    REMOTE_HTTPS_PORT_RANGE,
                ) as u16,
                share_ports: r.boolean(obj, "share_ports", p, dr.share_ports),
            }
        }
        None => d.remote,
    };

    let api = match r.section(root, "api", "") {
        Some(obj) => {
            let p = "api";
            r.unknown_keys(
                obj,
                p,
                &[
                    "timeout_secs",
                    "max_response_mb",
                    "follow_redirects",
                    "max_redirects",
                    "history_per_endpoint",
                    "use_system_certs",
                ],
            );
            let number = |r: &mut Reader, key: &str, default: u32, range: (u64, u64)| {
                r.int(obj, key, p, u64::from(default), range) as u32
            };
            ApiConfig {
                timeout_secs: number(&mut r, "timeout_secs", d.api.timeout_secs, (1, 600)),
                max_response_mb: number(
                    &mut r,
                    "max_response_mb",
                    d.api.max_response_mb,
                    (1, 1024),
                ),
                follow_redirects: r.boolean(obj, "follow_redirects", p, d.api.follow_redirects),
                max_redirects: number(&mut r, "max_redirects", d.api.max_redirects, (0, 50)),
                history_per_endpoint: number(
                    &mut r,
                    "history_per_endpoint",
                    d.api.history_per_endpoint,
                    (0, 200),
                ),
                use_system_certs: r.boolean(obj, "use_system_certs", p, d.api.use_system_certs),
            }
        }
        None => d.api,
    };

    let sql = match r.section(root, "sql", "") {
        Some(obj) => {
            let p = "sql";
            r.unknown_keys(
                obj,
                p,
                &[
                    "max_rows",
                    "query_timeout_secs",
                    "max_cell_chars",
                    "history_limit",
                ],
            );
            let mut number = |key: &str, default: u32, range: (u64, u64)| {
                r.int(obj, key, p, u64::from(default), range) as u32
            };
            SqlConfig {
                max_rows: number("max_rows", d.sql.max_rows, (100, 1_000_000)),
                query_timeout_secs: number(
                    "query_timeout_secs",
                    d.sql.query_timeout_secs,
                    (0, 86_400),
                ),
                max_cell_chars: number("max_cell_chars", d.sql.max_cell_chars, (50, 100_000)),
                history_limit: number("history_limit", d.sql.history_limit, (0, 100_000)),
            }
        }
        None => d.sql,
    };

    let diff = match r.section(root, "diff", "") {
        Some(obj) => {
            let p = "diff";
            r.unknown_keys(obj, p, &["default_view"]);
            DiffConfig {
                default_view: r.choice(
                    obj,
                    "default_view",
                    p,
                    d.diff.default_view,
                    &[
                        ("auto", DiffDefaultView::Auto),
                        ("inline", DiffDefaultView::Inline),
                        ("side_by_side", DiffDefaultView::SideBySide),
                    ],
                ),
            }
        }
        None => d.diff,
    };

    let session = match r.section(root, "session", "") {
        Some(obj) => {
            let p = "session";
            r.unknown_keys(
                obj,
                p,
                &[
                    "restore",
                    "max_lines_per_tab",
                    "max_save_delay_secs",
                    "confirm_close",
                    "close_timeout_ms",
                ],
            );
            SessionConfig {
                restore: r.boolean(obj, "restore", p, d.session.restore),
                max_lines_per_tab: r.int(
                    obj,
                    "max_lines_per_tab",
                    p,
                    d.session.max_lines_per_tab.into(),
                    SESSION_MAX_LINES_RANGE,
                ) as u32,
                max_save_delay_secs: r.int(
                    obj,
                    "max_save_delay_secs",
                    p,
                    d.session.max_save_delay_secs.into(),
                    SESSION_MAX_SAVE_DELAY_RANGE,
                ) as u32,
                confirm_close: r.choice(
                    obj,
                    "confirm_close",
                    p,
                    d.session.confirm_close,
                    &[
                        ("never", ConfirmClose::Never),
                        ("running", ConfirmClose::Running),
                        ("always", ConfirmClose::Always),
                    ],
                ),
                close_timeout_ms: r.int(
                    obj,
                    "close_timeout_ms",
                    p,
                    d.session.close_timeout_ms.into(),
                    SESSION_CLOSE_TIMEOUT_RANGE,
                ) as u32,
            }
        }
        None => d.session,
    };

    let browser = match r.section(root, "browser", "") {
        Some(obj) => {
            let p = "browser";
            r.unknown_keys(
                obj,
                p,
                &[
                    "detect_ports",
                    "embedded",
                    "open_on_detect",
                    "reload_on_restart",
                    "capture_console",
                    "search_url",
                ],
            );
            let db = &d.browser;
            let mut search_url = r.string(obj, "search_url", p, db.search_url.clone());
            if !search_url.contains("%s")
                || !(search_url.starts_with("https://") || search_url.starts_with("http://"))
            {
                r.warn(
                    "browser.search_url".to_owned(),
                    format!("must be an http(s) URL with %s; using {DEFAULT_SEARCH_URL}"),
                );
                search_url = DEFAULT_SEARCH_URL.to_owned();
            }
            BrowserConfig {
                detect_ports: r.boolean(obj, "detect_ports", p, db.detect_ports),
                embedded: r.boolean(obj, "embedded", p, db.embedded),
                open_on_detect: r.boolean(obj, "open_on_detect", p, db.open_on_detect),
                reload_on_restart: r.boolean(obj, "reload_on_restart", p, db.reload_on_restart),
                capture_console: r.boolean(obj, "capture_console", p, db.capture_console),
                search_url,
            }
        }
        None => d.browser.clone(),
    };

    let notifications = match r.section(root, "notifications", "") {
        Some(obj) => {
            let p = "notifications";
            r.unknown_keys(obj, p, &["enabled", "osc", "long_command_secs"]);
            NotificationsConfig {
                enabled: r.boolean(obj, "enabled", p, d.notifications.enabled),
                osc: r.boolean(obj, "osc", p, d.notifications.osc),
                long_command_secs: r.int(
                    obj,
                    "long_command_secs",
                    p,
                    d.notifications.long_command_secs.into(),
                    LONG_COMMAND_SECS_RANGE,
                ) as u32,
            }
        }
        None => d.notifications,
    };

    let updates = match r.section(root, "updates", "") {
        Some(obj) => {
            let p = "updates";
            r.unknown_keys(obj, p, &["check"]);
            UpdatesConfig {
                check: r.boolean(obj, "check", p, d.updates.check),
            }
        }
        None => d.updates,
    };

    let source_control = match r.section(root, "source_control", "") {
        Some(obj) => r.source_control(obj, &d.source_control),
        None => d.source_control.clone(),
    };

    let markdown = match r.section(root, "markdown", "") {
        Some(obj) => r.markdown(obj, &d.markdown),
        None => d.markdown,
    };

    let project = match r.section(root, "project", "") {
        Some(obj) => r.project(obj, &d.project),
        None => d.project,
    };

    let gpu = match r.section(root, "gpu", "") {
        Some(obj) => r.gpu(obj, &d.gpu),
        None => d.gpu,
    };

    let appearance = match r.section(root, "appearance", "") {
        Some(obj) => appearance::parse(&mut r, obj),
        None => d.appearance.clone(),
    };

    let profiles = match root.get("profiles") {
        Some(value) => r.profiles(value),
        None => d.profiles.clone(),
    };

    let ssh = match r.section(root, "ssh", "") {
        Some(obj) => r.ssh_global(obj),
        None => d.ssh.clone(),
    };

    let extensions = match r.section(root, "extensions", "") {
        Some(obj) => {
            let p = "extensions";
            // The ones that this build leaves out are accepted too.
            let specs = crate::extensions::specs();
            r.unknown_keys(obj, p, &specs.iter().map(|s| s.key).collect::<Vec<_>>());
            let mut on = d.extensions;
            for spec in specs {
                *on.slot(spec.id) = r.boolean(obj, spec.key, p, false);
            }
            on
        }
        None => d.extensions,
    };

    let keybindings = match r.section(root, "keybindings", "") {
        Some(obj) => r.keybindings(obj),
        None => d.keybindings.clone(),
    };

    Ok(Config {
        version: CONFIG_VERSION,
        font,
        ui_scale: r.float(root, "ui_scale", "", d.ui_scale, UI_SCALE_RANGE),
        padding: r.float(root, "padding", "", d.padding, PADDING_RANGE),
        cursor,
        ui,
        window,
        scrollback_lines: r.int(
            root,
            "scrollback_lines",
            "",
            d.scrollback_lines as u64,
            SCROLLBACK_RANGE,
        ) as usize,
        theme: r.string(root, "theme", "", d.theme.clone()),
        default_profile: r.opt_string(root, "default_profile", "", d.default_profile.clone()),
        profiles,
        appearance,
        api,
        sql,
        remote,
        behavior,
        layout,
        blocks,
        editor,
        history,
        external_editor,
        files,
        code_editor,
        diff,
        session,
        browser,
        notifications,
        updates,
        source_control,
        markdown,
        project,
        gpu,
        ssh,
        extensions,
        keybindings,
    })
}

/// `command` and `args` of a custom linter or formatter; `None` without a
/// usable command.
fn command_and_args(
    r: &mut Reader<'_>,
    entry: &Map<String, Value>,
    prefix: &str,
    disabled: bool,
) -> Option<(String, Vec<String>)> {
    let command = match entry.get("command") {
        Some(Value::String(s)) => s.clone(),
        Some(other) => {
            r.warn(
                join(prefix, "command"),
                format!("expected a string, found {}; ignored", kind(other)),
            );
            return None;
        }
        None if disabled => String::new(),
        None => {
            r.warn(
                join(prefix, "command"),
                "missing required string \"command\"; ignored".to_owned(),
            );
            return None;
        }
    };
    let args = match entry.get("args") {
        None => Vec::new(),
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|v| v.as_str().map(ToOwned::to_owned))
            .collect(),
        Some(other) => {
            r.warn(
                join(prefix, "args"),
                format!(
                    "expected an array of strings, found {}; using []",
                    kind(other)
                ),
            );
            Vec::new()
        }
    };
    Some((command, args))
}

fn parse_custom_linters(
    r: &mut Reader<'_>,
    obj: &Map<String, Value>,
) -> BTreeMap<String, CustomLinterConfig> {
    let mut out = BTreeMap::new();
    let Some(map) = r.section(obj, "linters", "code_editor") else {
        return out;
    };
    for (lang, val) in map {
        let prefix = format!("code_editor.linters.{lang}");
        let Some(entry) = val.as_object() else {
            r.warn(
                prefix,
                format!("expected an object, found {}; ignored", kind(val)),
            );
            continue;
        };
        r.unknown_keys(
            entry,
            &prefix,
            &["command", "args", "format", "pattern", "disabled"],
        );
        let disabled = r.boolean(entry, "disabled", &prefix, false);
        let Some((command, args)) = command_and_args(r, entry, &prefix, disabled) else {
            continue;
        };
        let format = match entry.get("format") {
            None => LinterOutputFormat::default(),
            Some(Value::String(s)) => match s.to_ascii_lowercase().as_str() {
                "biome" => LinterOutputFormat::Biome,
                "eslint" => LinterOutputFormat::Eslint,
                "ruff" => LinterOutputFormat::Ruff,
                "cargo" => LinterOutputFormat::Cargo,
                "tsc" => LinterOutputFormat::Tsc,
                "regex" => LinterOutputFormat::Regex,
                other => {
                    r.warn(
                        join(&prefix, "format"),
                        format!("unknown format {other:?}; using \"regex\""),
                    );
                    LinterOutputFormat::Regex
                }
            },
            Some(other) => {
                r.warn(
                    join(&prefix, "format"),
                    format!("expected a string, found {}; using \"regex\"", kind(other)),
                );
                LinterOutputFormat::Regex
            }
        };
        let pattern = match entry.get("pattern") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(other) => {
                r.warn(
                    join(&prefix, "pattern"),
                    format!("expected a string, found {}; ignored", kind(other)),
                );
                None
            }
        };
        out.insert(
            lang.clone(),
            CustomLinterConfig {
                command,
                args,
                format,
                pattern,
                disabled,
            },
        );
    }
    out
}

fn parse_custom_formatters(
    r: &mut Reader<'_>,
    obj: &Map<String, Value>,
) -> BTreeMap<String, CustomFormatterConfig> {
    let mut out = BTreeMap::new();
    let Some(map) = r.section(obj, "formatters", "code_editor") else {
        return out;
    };
    for (lang, val) in map {
        let prefix = format!("code_editor.formatters.{lang}");
        let Some(entry) = val.as_object() else {
            r.warn(
                prefix,
                format!("expected an object, found {}; ignored", kind(val)),
            );
            continue;
        };
        r.unknown_keys(entry, &prefix, &["command", "args", "disabled"]);
        let disabled = r.boolean(entry, "disabled", &prefix, false);
        let Some((command, args)) = command_and_args(r, entry, &prefix, disabled) else {
            continue;
        };
        out.insert(
            lang.clone(),
            CustomFormatterConfig {
                command,
                args,
                disabled,
            },
        );
    }
    out
}

fn parse_snippets_config(r: &mut Reader<'_>, obj: &Map<String, Value>) -> SnippetsConfig {
    let mut cfg = SnippetsConfig::default();
    let Some(section) = r.section(obj, "snippets", "code_editor") else {
        return cfg;
    };
    let p = "code_editor.snippets";
    r.unknown_keys(section, p, &["enabled", "by_language"]);
    cfg.enabled = r.boolean(section, "enabled", p, cfg.enabled);
    if let Some(langs) = r.section(section, "by_language", p) {
        for (lang, val) in langs {
            let lang_path = format!("{p}.by_language.{lang}");
            let Some(arr) = val.as_array() else {
                r.warn(
                    lang_path,
                    format!(
                        "expected an array of snippets, found {}; ignored",
                        kind(val)
                    ),
                );
                continue;
            };
            let mut list = Vec::new();
            for (idx, item) in arr.iter().enumerate() {
                match serde_json::from_value::<crate::files::snippets::UserSnippet>(item.clone()) {
                    Ok(snip) if !snip.prefix.is_empty() => list.push(snip),
                    Ok(_) => r.warn(
                        format!("{lang_path}[{idx}]"),
                        "snippet prefix must not be empty; ignored".to_owned(),
                    ),
                    Err(err) => r.warn(
                        format!("{lang_path}[{idx}]"),
                        format!("invalid snippet entry: {err}; ignored"),
                    ),
                }
            }
            if !list.is_empty() {
                cfg.by_language
                    .insert(lang.trim().to_ascii_lowercase(), list);
            }
        }
    }
    cfg
}

fn parse_lsp_config(r: &mut Reader<'_>, obj: &Map<String, Value>) -> LspConfig {
    let mut cfg = LspConfig::default();
    let Some(section) = r.section(obj, "lsp", "code_editor") else {
        return cfg;
    };
    let p = "code_editor.lsp";
    r.unknown_keys(
        section,
        p,
        &[
            "enabled",
            "idle_timeout_secs",
            "max_servers",
            "max_file_size_kb",
            "hover",
            "signature_help",
            "suppress_redundant_cli_linters",
            "servers",
        ],
    );
    cfg.enabled = r.boolean(section, "enabled", p, cfg.enabled);
    cfg.idle_timeout_secs = r.int(
        section,
        "idle_timeout_secs",
        p,
        cfg.idle_timeout_secs.into(),
        LSP_IDLE_TIMEOUT_RANGE,
    ) as u32;
    cfg.max_servers = r.int(
        section,
        "max_servers",
        p,
        cfg.max_servers.into(),
        LSP_MAX_SERVERS_RANGE,
    ) as u8;
    cfg.max_file_size_kb = r.int(
        section,
        "max_file_size_kb",
        p,
        cfg.max_file_size_kb.into(),
        LSP_MAX_FILE_SIZE_KB_RANGE,
    ) as u32;
    cfg.hover = r.boolean(section, "hover", p, cfg.hover);
    cfg.signature_help = r.boolean(section, "signature_help", p, cfg.signature_help);
    cfg.suppress_redundant_cli_linters = r.boolean(
        section,
        "suppress_redundant_cli_linters",
        p,
        cfg.suppress_redundant_cli_linters,
    );
    if let Some(servers) = r.section(section, "servers", p) {
        for (name, val) in servers {
            let sp = format!("{p}.servers.{name}");
            match serde_json::from_value::<LspServerConfig>(val.clone()) {
                Ok(scfg) => {
                    cfg.servers.insert(name.trim().to_ascii_lowercase(), scfg);
                }
                Err(err) => r.warn(sp, format!("invalid LSP server entry: {err}; ignored")),
            }
        }
    }
    cfg
}

/// Migration chain of `config.json` up to [`CONFIG_VERSION`].
fn migrate_config(value: Value, warnings: &mut Vec<ConfigWarning>) -> Value {
    migrate(value, CONFIG_VERSION, CONFIG_MIGRATIONS, warnings)
}

/// Runs `migrations` on `value` from its `"version"` (1 when missing) up to
/// `current`. A newer version is read as is, with a warning.
pub(crate) fn migrate(
    mut value: Value,
    current: u32,
    migrations: &[fn(Value) -> Value],
    warnings: &mut Vec<ConfigWarning>,
) -> Value {
    let version = match value.get("version") {
        None => 1,
        Some(v) => match v.as_u64() {
            Some(n) if n >= 1 => u32::try_from(n).unwrap_or(u32::MAX),
            _ => {
                warnings.push(ConfigWarning::new(
                    "version",
                    format!("expected a version number >= 1, found {v}; reading as version 1"),
                ));
                1
            }
        },
    };
    if version > current {
        warnings.push(ConfigWarning::new(
            "version",
            format!(
                "written by a newer xlr8 (version {version}, supported {current}); \
                 unknown keys are ignored"
            ),
        ));
        return value;
    }
    for migration in migrations
        .iter()
        .skip(version as usize - 1)
        .take((current - version) as usize)
    {
        value = migration(value);
    }
    value
}

/// JSON type name for warnings.
pub(crate) fn kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

pub(crate) fn join(prefix: &str, key: &str) -> String {
    if prefix.is_empty() {
        key.to_owned()
    } else {
        format!("{prefix}.{key}")
    }
}

/// Field-by-field reader that records every correction as a warning.
pub(crate) struct Reader<'w> {
    pub warnings: &'w mut Vec<ConfigWarning>,
}

impl Reader<'_> {
    pub fn warn(&mut self, path: String, message: String) {
        self.warnings.push(ConfigWarning { path, message });
    }

    fn wrong_type(
        &mut self,
        path: String,
        expected: &str,
        found: &Value,
        default: impl fmt::Display,
    ) {
        self.warn(
            path,
            format!(
                "expected {expected}, found {}; using the default ({default})",
                kind(found)
            ),
        );
    }

    /// Warns about every key of `obj` not in `known`.
    pub fn unknown_keys(&mut self, obj: &Map<String, Value>, prefix: &str, known: &[&str]) {
        for key in obj.keys() {
            if !known.contains(&key.as_str()) {
                self.warn(join(prefix, key), "unknown key, ignored".to_owned());
            }
        }
    }

    /// The object at `key`; `None` when missing or not an object (warned).
    pub fn section<'v>(
        &mut self,
        obj: &'v Map<String, Value>,
        key: &str,
        prefix: &str,
    ) -> Option<&'v Map<String, Value>> {
        match obj.get(key)? {
            Value::Object(map) => Some(map),
            other => {
                self.warn(
                    join(prefix, key),
                    format!(
                        "expected an object, found {}; using the defaults",
                        kind(other)
                    ),
                );
                None
            }
        }
    }

    pub fn float(
        &mut self,
        obj: &Map<String, Value>,
        key: &str,
        prefix: &str,
        default: f32,
        (min, max): (f32, f32),
    ) -> f32 {
        let Some(v) = obj.get(key) else {
            return default;
        };
        let Some(n) = v.as_f64() else {
            self.wrong_type(join(prefix, key), "a number", v, default);
            return default;
        };
        let n = n as f32;
        if n < min || n > max {
            let clamped = n.clamp(min, max);
            self.warn(
                join(prefix, key),
                format!("{n} is out of range {min}..{max}; using {clamped}"),
            );
            return clamped;
        }
        n
    }

    pub fn int(
        &mut self,
        obj: &Map<String, Value>,
        key: &str,
        prefix: &str,
        default: u64,
        (min, max): (u64, u64),
    ) -> u64 {
        let Some(v) = obj.get(key) else {
            return default;
        };
        let n = match v {
            Value::Number(num) => num.as_f64().filter(|f| f.fract() == 0.0),
            _ => None,
        };
        let Some(n) = n else {
            self.wrong_type(join(prefix, key), "an integer", v, default);
            return default;
        };
        if n < min as f64 || n > max as f64 {
            let clamped = n.clamp(min as f64, max as f64) as u64;
            self.warn(
                join(prefix, key),
                format!("{n} is out of range {min}..{max}; using {clamped}"),
            );
            return clamped;
        }
        n as u64
    }

    pub fn boolean(
        &mut self,
        obj: &Map<String, Value>,
        key: &str,
        prefix: &str,
        default: bool,
    ) -> bool {
        match obj.get(key) {
            None => default,
            Some(Value::Bool(b)) => *b,
            Some(v) => {
                self.wrong_type(join(prefix, key), "true or false", v, default);
                default
            }
        }
    }

    pub fn string(
        &mut self,
        obj: &Map<String, Value>,
        key: &str,
        prefix: &str,
        default: String,
    ) -> String {
        match obj.get(key) {
            None => default,
            Some(Value::String(s)) => s.clone(),
            Some(v) => {
                self.wrong_type(join(prefix, key), "a string", v, format!("{default:?}"));
                default
            }
        }
    }

    pub fn opt_string(
        &mut self,
        obj: &Map<String, Value>,
        key: &str,
        prefix: &str,
        default: Option<String>,
    ) -> Option<String> {
        match obj.get(key) {
            None => default,
            Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(v) => {
                self.wrong_type(
                    join(prefix, key),
                    "a string or null",
                    v,
                    format!("{default:?}"),
                );
                default
            }
        }
    }

    /// One of the string values in `choices`; the default otherwise (warned).
    pub fn choice<T: Copy + PartialEq>(
        &mut self,
        obj: &Map<String, Value>,
        key: &str,
        prefix: &str,
        default: T,
        choices: &[(&str, T)],
    ) -> T {
        let Some(v) = obj.get(key) else {
            return default;
        };
        let found = v
            .as_str()
            .and_then(|s| choices.iter().find(|(name, _)| *name == s))
            .map(|(_, t)| *t);
        if let Some(t) = found {
            return t;
        }
        let names: Vec<String> = choices.iter().map(|(n, _)| format!("{n:?}")).collect();
        let default_name = choices
            .iter()
            .find(|(_, t)| *t == default)
            .map_or("", |(n, _)| n);
        self.warn(
            join(prefix, key),
            format!(
                "expected one of {}, found {v}; using {default_name:?}",
                names.join(", ")
            ),
        );
        default
    }

    fn markdown(&mut self, obj: &Map<String, Value>, d: &MarkdownConfig) -> MarkdownConfig {
        let p = "markdown";
        self.unknown_keys(obj, p, &["remote_images", "mermaid"]);
        MarkdownConfig {
            remote_images: self.boolean(obj, "remote_images", p, d.remote_images),
            mermaid: self.boolean(obj, "mermaid", p, d.mermaid),
        }
    }

    fn project(&mut self, obj: &Map<String, Value>, d: &ProjectConfig) -> ProjectConfig {
        let p = "project";
        self.unknown_keys(obj, p, &["env_quotes", "hide_env_values", "alerts"]);
        ProjectConfig {
            env_quotes: self.boolean(obj, "env_quotes", p, d.env_quotes),
            hide_env_values: self.boolean(obj, "hide_env_values", p, d.hide_env_values),
            alerts: self.boolean(obj, "alerts", p, d.alerts),
        }
    }

    fn gpu(&mut self, obj: &Map<String, Value>, d: &GpuConfig) -> GpuConfig {
        let p = "gpu";
        self.unknown_keys(obj, p, &["power_preference"]);
        GpuConfig {
            power_preference: self.choice(
                obj,
                "power_preference",
                p,
                d.power_preference,
                &[
                    ("low_power", GpuPowerPreference::LowPower),
                    ("high_performance", GpuPowerPreference::HighPerformance),
                ],
            ),
        }
    }

    fn source_control(
        &mut self,
        obj: &Map<String, Value>,
        d: &SourceControlConfig,
    ) -> SourceControlConfig {
        let p = "source_control";
        self.unknown_keys(
            obj,
            p,
            &[
                "auto_fetch_minutes",
                "confirm_discard",
                "smart_commit",
                "graph_page_size",
                "ai",
            ],
        );
        let ai = match self.section(obj, "ai", p) {
            Some(ai) => {
                let p = "source_control.ai";
                self.unknown_keys(
                    ai,
                    p,
                    &["model", "max_diff_kb", "recent_commits", "system_prompt"],
                );
                AiConfig {
                    model: self
                        .string(ai, "model", p, d.ai.model.clone())
                        .trim()
                        .to_owned(),
                    max_diff_kb: self.int(
                        ai,
                        "max_diff_kb",
                        p,
                        d.ai.max_diff_kb.into(),
                        AI_MAX_DIFF_KB_RANGE,
                    ) as u32,
                    recent_commits: self.int(
                        ai,
                        "recent_commits",
                        p,
                        d.ai.recent_commits.into(),
                        AI_RECENT_COMMITS_RANGE,
                    ) as u32,
                    system_prompt: self.opt_string(
                        ai,
                        "system_prompt",
                        p,
                        d.ai.system_prompt.clone(),
                    ),
                }
            }
            None => d.ai.clone(),
        };
        SourceControlConfig {
            auto_fetch_minutes: self.int(
                obj,
                "auto_fetch_minutes",
                p,
                d.auto_fetch_minutes.into(),
                AUTO_FETCH_MINUTES_RANGE,
            ) as u32,
            confirm_discard: self.boolean(obj, "confirm_discard", p, d.confirm_discard),
            smart_commit: self.choice(
                obj,
                "smart_commit",
                p,
                d.smart_commit,
                &[
                    ("ask", SmartCommit::Ask),
                    ("always", SmartCommit::Always),
                    ("never", SmartCommit::Never),
                ],
            ),
            graph_page_size: self.int(
                obj,
                "graph_page_size",
                p,
                d.graph_page_size.into(),
                GRAPH_PAGE_SIZE_RANGE,
            ) as u32,
            ai,
        }
    }

    /// Map action → combo (string or null). Values of other types are
    /// skipped with a warning.
    fn binding_map(
        &mut self,
        obj: &Map<String, Value>,
        prefix: &str,
    ) -> BTreeMap<String, Option<String>> {
        let mut map = BTreeMap::new();
        for (action, v) in obj {
            match v {
                Value::Null => {
                    map.insert(action.clone(), None);
                }
                Value::String(s) => {
                    map.insert(action.clone(), Some(s.clone()));
                }
                other => self.warn(
                    join(prefix, action),
                    format!(
                        "expected a key combination or null, found {}; ignored",
                        kind(other)
                    ),
                ),
            }
        }
        map
    }

    /// `profiles`: a list of objects. A profile without `name` or with a
    /// field of the wrong type is dropped (warned); an unknown `integration`
    /// falls back to `auto`; a repeated name keeps the first.
    fn profiles(&mut self, value: &Value) -> Vec<ProfileConfig> {
        let Value::Array(items) = value else {
            self.warn(
                "profiles".to_owned(),
                format!("expected a list, found {}; ignored", kind(value)),
            );
            return Vec::new();
        };
        let mut profiles: Vec<ProfileConfig> = Vec::new();
        for (i, item) in items.iter().enumerate() {
            let path = format!("profiles[{i}]");
            let Some(profile) = self.profile(item, &path) else {
                continue;
            };
            if profiles
                .iter()
                .any(|p| p.name.eq_ignore_ascii_case(&profile.name))
            {
                self.warn(
                    path,
                    format!(
                        "profile {:?} is defined twice; the first one is used",
                        profile.name
                    ),
                );
                continue;
            }
            profiles.push(profile);
        }
        profiles
    }

    fn profile(&mut self, value: &Value, path: &str) -> Option<ProfileConfig> {
        let Value::Object(obj) = value else {
            self.warn(
                path.to_owned(),
                format!("expected an object, found {}; profile ignored", kind(value)),
            );
            return None;
        };
        self.unknown_keys(
            obj,
            path,
            &[
                "name",
                "command",
                "args",
                "env",
                "cwd",
                "icon",
                "integration",
                "hidden",
                "ssh",
            ],
        );
        let name = match obj.get("name") {
            Some(Value::String(name)) if !name.trim().is_empty() => name.clone(),
            Some(other) if !other.is_string() => {
                return self.drop_profile(path, "name", "a string", other);
            }
            _ => {
                self.warn(
                    path.to_owned(),
                    "profile without a name; ignored".to_owned(),
                );
                return None;
            }
        };
        let opt_string = |key: &str| -> Result<Option<String>, &Value> {
            match obj.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(s)) => Ok(Some(s.clone())),
                Some(other) => Err(other),
            }
        };
        let command = match opt_string("command") {
            Ok(v) => v,
            Err(v) => return self.drop_profile(path, "command", "a string or null", v),
        };
        let cwd = match opt_string("cwd") {
            Ok(v) => v,
            Err(v) => return self.drop_profile(path, "cwd", "a string or null", v),
        };
        let icon = match opt_string("icon") {
            Ok(v) => v,
            Err(v) => return self.drop_profile(path, "icon", "a string or null", v),
        };
        let args = match obj.get("args") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(items)) => {
                let mut args = Vec::with_capacity(items.len());
                for item in items {
                    match item {
                        Value::String(arg) => args.push(arg.clone()),
                        other => {
                            return self.drop_profile(path, "args", "a list of strings", other);
                        }
                    }
                }
                args
            }
            Some(other) => return self.drop_profile(path, "args", "a list of strings", other),
        };
        let env = match obj.get("env") {
            None | Some(Value::Null) => BTreeMap::new(),
            Some(Value::Object(vars)) => {
                let mut env = BTreeMap::new();
                for (key, v) in vars {
                    match v {
                        Value::String(s) => {
                            env.insert(key.clone(), Some(s.clone()));
                        }
                        Value::Null => {
                            env.insert(key.clone(), None);
                        }
                        other => {
                            return self.drop_profile(
                                path,
                                &format!("env.{key}"),
                                "a string or null",
                                other,
                            );
                        }
                    }
                }
                env
            }
            Some(other) => return self.drop_profile(path, "env", "an object", other),
        };
        let hidden = match obj.get("hidden") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(other) => return self.drop_profile(path, "hidden", "true or false", other),
        };
        let integration = self.choice(
            obj,
            "integration",
            path,
            IntegrationMode::Auto,
            &[
                ("auto", IntegrationMode::Auto),
                ("off", IntegrationMode::Off),
            ],
        );
        let ssh = match obj.get("ssh") {
            None | Some(Value::Null) => None,
            Some(value) => Some(self.profile_ssh(value, path)?),
        };
        if ssh.is_some() && (command.is_some() || !args.is_empty()) {
            self.warn(
                path.to_owned(),
                "an SSH profile ignores command and args".to_owned(),
            );
        }
        Some(ProfileConfig {
            name,
            command,
            args,
            env,
            cwd,
            icon,
            integration,
            hidden,
            ssh,
        })
    }

    /// `profiles[].ssh`. A wrong type, a missing host or a malformed
    /// forwarding drops the whole profile (warned).
    fn profile_ssh(&mut self, value: &Value, path: &str) -> Option<SshConfig> {
        let Value::Object(obj) = value else {
            return self.drop_profile(path, "ssh", "an object", value);
        };
        let path_ssh = join(path, "ssh");
        self.unknown_keys(
            obj,
            &path_ssh,
            &[
                "host",
                "user",
                "port",
                "identity_file",
                "remote_cwd",
                "forwards",
                "remember_password",
            ],
        );
        let config: SshConfig = match serde_json::from_value(value.clone()) {
            Ok(config) => config,
            Err(err) => {
                self.warn(path_ssh, format!("{err}; profile ignored"));
                return None;
            }
        };
        if let Err((key, message)) = config.check() {
            self.warn(join(&path_ssh, &key), format!("{message}; profile ignored"));
            return None;
        }
        Some(config)
    }

    fn ssh_global(&mut self, obj: &Map<String, Value>) -> SshGlobal {
        self.unknown_keys(obj, "ssh", &["command", "read_ssh_config"]);
        let d = SshGlobal::default();
        SshGlobal {
            command: self
                .opt_string(obj, "command", "ssh", d.command)
                .filter(|command| !command.trim().is_empty()),
            read_ssh_config: self.boolean(obj, "read_ssh_config", "ssh", d.read_ssh_config),
        }
    }

    /// Warns that the profile at `path` is dropped for a field of the wrong
    /// type.
    fn drop_profile<T>(
        &mut self,
        path: &str,
        key: &str,
        expected: &str,
        found: &Value,
    ) -> Option<T> {
        self.warn(
            join(path, key),
            format!(
                "expected {expected}, found {}; profile ignored",
                kind(found)
            ),
        );
        None
    }

    /// `external_editor`: `preferred` is any string here (an unknown id is
    /// warned when the editor is resolved, against the detected list);
    /// `custom` without a usable `program` is dropped with a warning.
    fn external_editor(&mut self, obj: &Map<String, Value>) -> ExternalEditorConfig {
        let p = "external_editor";
        self.unknown_keys(obj, p, &["preferred", "custom"]);
        let d = ExternalEditorConfig::default();
        let mut preferred = self.string(obj, "preferred", p, d.preferred.clone());
        if preferred.trim().is_empty() {
            self.warn(
                join(p, "preferred"),
                "empty editor id; using \"auto\"".to_owned(),
            );
            preferred = d.preferred;
        }
        let custom = match obj.get("custom") {
            None | Some(Value::Null) => None,
            Some(Value::Object(c)) => self.custom_editor(c, &join(p, "custom")),
            Some(other) => {
                self.warn(
                    join(p, "custom"),
                    format!("expected an object or null, found {}; ignored", kind(other)),
                );
                None
            }
        };
        if preferred == "custom" && custom.is_none() {
            self.warn(
                join(p, "preferred"),
                "\"custom\" needs `external_editor.custom.program`; using \"auto\"".to_owned(),
            );
            preferred = "auto".to_owned();
        }
        ExternalEditorConfig { preferred, custom }
    }

    fn custom_editor(&mut self, obj: &Map<String, Value>, p: &str) -> Option<CustomEditor> {
        self.unknown_keys(
            obj,
            p,
            &[
                "program",
                "args_folder",
                "args_file",
                "args_line",
                "terminal",
            ],
        );
        let d = CustomEditor::default();
        let program = match obj.get("program") {
            Some(Value::String(s)) if !s.trim().is_empty() => PathBuf::from(s),
            Some(other) if !other.is_string() => {
                self.warn(
                    join(p, "program"),
                    format!(
                        "expected a string, found {}; custom editor ignored",
                        kind(other)
                    ),
                );
                return None;
            }
            _ => {
                self.warn(
                    join(p, "program"),
                    "missing or empty; custom editor ignored".to_owned(),
                );
                return None;
            }
        };
        Some(CustomEditor {
            program,
            args_folder: self.string_list(obj, "args_folder", p, d.args_folder),
            args_file: self.string_list(obj, "args_file", p, d.args_file),
            args_line: self.string_list(obj, "args_line", p, d.args_line),
            terminal: self.boolean(obj, "terminal", p, d.terminal),
        })
    }

    /// A list of strings; the default when missing or of another type
    /// (warned).
    fn string_list(
        &mut self,
        obj: &Map<String, Value>,
        key: &str,
        prefix: &str,
        default: Vec<String>,
    ) -> Vec<String> {
        let Some(v) = obj.get(key) else {
            return default;
        };
        let list = match v {
            Value::Array(items) => items
                .iter()
                .map(|item| item.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>(),
            _ => None,
        };
        match list {
            Some(list) => list,
            None => {
                self.wrong_type(
                    join(prefix, key),
                    "a list of strings",
                    v,
                    format!("{default:?}"),
                );
                default
            }
        }
    }

    fn panel_sides(&mut self, layout: &Map<String, Value>) -> PanelSidesConfig {
        let mut cfg = PanelSidesConfig::default();
        let Some(obj) = self.section(layout, "panels", "layout") else {
            return cfg;
        };
        let p = "layout.panels";
        self.unknown_keys(obj, p, &["sessions", "files", "changes"]);
        let sides = [("left", PanelSide::Left), ("right", PanelSide::Right)];
        cfg.sessions = self.choice(obj, "sessions", p, cfg.sessions, &sides);
        cfg.files = self.choice(obj, "files", p, cfg.files, &sides);
        cfg.changes = self.choice(obj, "changes", p, cfg.changes, &sides);
        cfg
    }

    fn status_bar(&mut self, layout: &Map<String, Value>) -> StatusBarConfig {
        let mut cfg = StatusBarConfig::default();
        let Some(obj) = self.section(layout, "status_bar", "layout") else {
            return cfg;
        };
        let p = "layout.status_bar";
        self.unknown_keys(obj, p, &["visible", "items"]);
        cfg.visible = self.boolean(obj, "visible", p, cfg.visible);
        match obj.get("items") {
            None => {}
            Some(Value::Array(values)) => {
                cfg.items.clear();
                for (i, value) in values.iter().enumerate() {
                    let item = StatusItem::ALL
                        .into_iter()
                        .find(|item| value.as_str() == Some(item.name()));
                    match item {
                        Some(item) if !cfg.items.contains(&item) => cfg.items.push(item),
                        _ => self.warn(
                            format!("{p}.items[{i}]"),
                            "expected \"profile\", \"cwd\", \"branch\" or \"activity\" once; ignored"
                                .to_owned(),
                        ),
                    }
                }
            }
            Some(_) => self.warn(
                format!("{p}.items"),
                "expected an array; using the default".to_owned(),
            ),
        }
        cfg
    }

    fn mosaic_style(&mut self, layout: &Map<String, Value>) -> MosaicConfig {
        let mut cfg = MosaicConfig::default();
        let Some(obj) = self.section(layout, "mosaic", "layout") else {
            return cfg;
        };
        let p = "layout.mosaic";
        self.unknown_keys(obj, p, &["gap", "pane_headers", "focus_border"]);
        cfg.gap = self.float(obj, "gap", p, cfg.gap, MOSAIC_GAP_RANGE);
        cfg.pane_headers = self.boolean(obj, "pane_headers", p, cfg.pane_headers);
        cfg.focus_border = self.boolean(obj, "focus_border", p, cfg.focus_border);
        cfg
    }

    fn keybindings(&mut self, obj: &Map<String, Value>) -> KeybindingsConfig {
        let p = "keybindings";
        let mut general = obj.clone();
        let mut cfg = KeybindingsConfig::default();
        for os in ["windows", "linux", "macos"] {
            let Some(section) = general.remove(os) else {
                continue;
            };
            let path = join(p, os);
            let map = match &section {
                Value::Object(map) => self.binding_map(map, &path),
                other => {
                    self.warn(
                        path,
                        format!("expected an object, found {}; ignored", kind(other)),
                    );
                    continue;
                }
            };
            match os {
                "windows" => cfg.windows = map,
                "linux" => cfg.linux = map,
                _ => cfg.macos = map,
            }
        }
        cfg.all = self.binding_map(&general, p);
        cfg
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> (Config, Vec<ConfigWarning>) {
        let mut warnings = Vec::new();
        let cfg = parse_config(text, &mut warnings).expect("valid syntax");
        (cfg, warnings)
    }

    fn warned(warnings: &[ConfigWarning], path: &str) -> bool {
        warnings.iter().any(|w| w.path == path)
    }

    #[test]
    fn ssh_profiles() {
        let (cfg, warnings) = parse(
            r#"{"profiles": [
                {"name": "api-prod", "ssh": {
                    "host": "api.example.com", "user": "deploy", "port": 2222,
                    "identity_file": "~/.ssh/id_ed25519", "remote_cwd": "/srv/api",
                    "forwards": [{"kind": "local", "listen": "5432", "target": "localhost:5432"}],
                    "remember_password": false}},
                {"name": "no-host", "ssh": {"user": "me"}},
                {"name": "port-zero", "ssh": {"host": "h", "port": 0}},
                {"name": "bad-forward", "ssh": {"host": "h",
                    "forwards": [{"kind": "local", "listen": "80"}]}},
                {"name": "extra", "command": "bash", "ssh": {"host": "h"}}
            ], "ssh": {"command": "C:/git/ssh.exe", "read_ssh_config": false}}"#,
        );
        let names: Vec<_> = cfg.profiles.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["api-prod", "extra"]);
        let ssh = cfg.profiles[0].ssh.as_ref().expect("ssh");
        assert_eq!(ssh.port, Some(2222));
        assert_eq!(ssh.forwards.len(), 1);
        for path in [
            "profiles[1].ssh",
            "profiles[2].ssh.port",
            "profiles[3].ssh.forwards[0]",
            "profiles[4]",
        ] {
            assert!(warned(&warnings, path), "{path}: {warnings:?}");
        }
        assert_eq!(cfg.ssh.command.as_deref(), Some("C:/git/ssh.exe"));
        assert!(!cfg.ssh.read_ssh_config);
        assert!(parse("{}").0.ssh.read_ssh_config);
    }

    #[test]
    fn profiles_parse_with_defaults() {
        let (cfg, warnings) = parse(
            r#"{"profiles": [
                {"name": "Dev pwsh", "command": "pwsh.exe", "cwd": "~/dev",
                 "env": {"RUST_LOG": "debug", "NO_COLOR": null}, "icon": "terminal"},
                {"name": "Ubuntu zsh", "command": "wsl.exe",
                 "args": ["-d", "Ubuntu", "--", "zsh"], "integration": "off"}
            ]}"#,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let [dev, wsl] = cfg.profiles.as_slice() else {
            panic!("two profiles: {:?}", cfg.profiles);
        };
        assert_eq!(dev.name, "Dev pwsh");
        assert_eq!(dev.command.as_deref(), Some("pwsh.exe"));
        assert!(dev.args.is_empty());
        assert_eq!(dev.cwd.as_deref(), Some("~/dev"));
        assert_eq!(dev.icon.as_deref(), Some("terminal"));
        assert_eq!(dev.env.get("RUST_LOG"), Some(&Some("debug".to_owned())));
        assert_eq!(dev.env.get("NO_COLOR"), Some(&None));
        assert_eq!(dev.integration, IntegrationMode::Auto);
        assert!(!dev.hidden);
        assert_eq!(wsl.args, ["-d", "Ubuntu", "--", "zsh"]);
        assert_eq!(wsl.integration, IntegrationMode::Off);
    }

    #[test]
    fn profile_without_name_is_dropped() {
        let (cfg, warnings) = parse(
            r#"{"profiles": [
                {"command": "bash"},
                {"name": "  ", "command": "bash"},
                {"name": 3, "command": "bash"},
                "bash",
                {"name": "ok", "command": "bash"}
            ]}"#,
        );
        assert_eq!(cfg.profiles.len(), 1);
        assert_eq!(cfg.profiles[0].name, "ok");
        for path in [
            "profiles[0]",
            "profiles[1]",
            "profiles[2].name",
            "profiles[3]",
        ] {
            assert!(warned(&warnings, path), "{path}: {warnings:?}");
        }
    }

    #[test]
    fn profile_with_wrong_types_is_dropped() {
        let (cfg, warnings) = parse(
            r#"{"default_profile": "ok", "profiles": [
                {"name": "a", "command": 1},
                {"name": "b", "command": "x", "args": "-l"},
                {"name": "c", "command": "x", "args": ["-l", 2]},
                {"name": "d", "command": "x", "env": {"A": 1}},
                {"name": "e", "command": "x", "hidden": "yes"},
                {"name": "f", "command": "x", "cwd": []},
                {"name": "ok", "command": "x"}
            ]}"#,
        );
        assert_eq!(cfg.profiles.len(), 1);
        // The rest of the file still applies.
        assert_eq!(cfg.default_profile.as_deref(), Some("ok"));
        for path in [
            "profiles[0].command",
            "profiles[1].args",
            "profiles[2].args",
            "profiles[3].env.A",
            "profiles[4].hidden",
            "profiles[5].cwd",
        ] {
            assert!(warned(&warnings, path), "{path}: {warnings:?}");
        }
    }

    #[test]
    fn invalid_integration_falls_back_to_auto() {
        let (cfg, warnings) =
            parse(r#"{"profiles": [{"name": "a", "command": "bash", "integration": "on"}]}"#);
        assert_eq!(cfg.profiles[0].integration, IntegrationMode::Auto);
        assert!(warned(&warnings, "profiles[0].integration"));
    }

    #[test]
    fn hidden_profile_needs_no_command() {
        let (cfg, warnings) =
            parse(r#"{"profiles": [{"name": "Command Prompt", "hidden": true}]}"#);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(cfg.profiles[0].command, None);
        assert!(cfg.profiles[0].hidden);
    }

    #[test]
    fn profiles_other_problems() {
        let (cfg, warnings) = parse(r#"{"profiles": {"name": "a"}}"#);
        assert!(cfg.profiles.is_empty());
        assert!(warned(&warnings, "profiles"));
        let (cfg, warnings) = parse(
            r#"{"profiles": [
                {"name": "Dup", "command": "a", "colour": "red"},
                {"name": "dup", "command": "b"}
            ]}"#,
        );
        assert_eq!(cfg.profiles.len(), 1);
        assert_eq!(cfg.profiles[0].command.as_deref(), Some("a"));
        assert!(warned(&warnings, "profiles[0].colour"));
        assert!(warned(&warnings, "profiles[1]"));
    }

    #[test]
    fn empty_object_is_defaults() {
        let (cfg, warnings) = parse("{}");
        assert_eq!(cfg, Config::default());
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn files_diff_and_external_editor_defaults() {
        let d = Config::default();
        assert_eq!(d.external_editor.preferred, "auto");
        assert_eq!(d.external_editor.custom, None);
        assert!(d.files.show_hidden);
        assert!(d.files.respect_gitignore);
        assert_eq!(d.diff.default_view, DiffDefaultView::Auto);
        let c = CustomEditor::default();
        for args in [&c.args_folder, &c.args_file, &c.args_line] {
            assert_eq!(args, &["{path}"]);
        }
        assert!(!c.terminal);
    }

    #[test]
    fn files_diff_and_external_editor_parse() {
        let (cfg, warnings) = parse(
            r#"{
              "external_editor": {
                "preferred": "custom",
                "custom": {"program": "C:/Tools/MyEditor/editor.exe", "args_line": ["--goto", "{path}:{line}"]}
              },
              "files": {"show_hidden": false, "respect_gitignore": false},
              "diff": {"default_view": "side_by_side"}
            }"#,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(cfg.external_editor.preferred, "custom");
        let custom = cfg.external_editor.custom.expect("custom editor");
        assert_eq!(
            custom.program,
            PathBuf::from("C:/Tools/MyEditor/editor.exe")
        );
        assert_eq!(custom.args_line, ["--goto", "{path}:{line}"]);
        assert_eq!(custom.args_file, ["{path}"]);
        assert_eq!(custom.args_folder, ["{path}"]);
        assert!(!custom.terminal);
        assert!(!cfg.files.show_hidden);
        assert!(!cfg.files.respect_gitignore);
        assert_eq!(cfg.diff.default_view, DiffDefaultView::SideBySide);
        // An editor id is kept as written: it is checked against the
        // detected editors when used.
        let (cfg, warnings) = parse(r#"{"external_editor": {"preferred": "jetbrains:idea"}}"#);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(cfg.external_editor.preferred, "jetbrains:idea");
    }

    #[test]
    fn files_diff_and_external_editor_problems_fall_back() {
        let (cfg, warnings) = parse(
            r#"{
              "external_editor": {"preferred": "custom", "custom": {"args_line": ["x"]}, "extra": 1},
              "files": {"show_hidden": "yes"},
              "diff": {"default_view": "split"}
            }"#,
        );
        assert_eq!(cfg.external_editor, ExternalEditorConfig::default());
        assert!(cfg.files.show_hidden);
        assert_eq!(cfg.diff.default_view, DiffDefaultView::Auto);
        for path in [
            "external_editor.extra",
            "external_editor.custom.program",
            "external_editor.preferred",
            "files.show_hidden",
            "diff.default_view",
        ] {
            assert!(warned(&warnings, path), "{path}: {warnings:?}");
        }
        let (cfg, warnings) = parse(
            r#"{"external_editor": {"preferred": "", "custom": {"program": "ed", "args_file": "x", "terminal": true}}}"#,
        );
        assert_eq!(cfg.external_editor.preferred, "auto");
        let custom = cfg.external_editor.custom.expect("custom editor");
        assert_eq!(custom.args_file, ["{path}"]);
        assert!(custom.terminal);
        assert!(warned(&warnings, "external_editor.preferred"));
        assert!(warned(&warnings, "external_editor.custom.args_file"));
        let (_, warnings) = parse(r#"{"files": 1, "diff": [], "external_editor": "code"}"#);
        for path in ["files", "diff", "external_editor"] {
            assert!(warned(&warnings, path), "{path}: {warnings:?}");
        }
    }

    #[test]
    fn defaults_match_v0_4_0() {
        let d = Config::default();
        // SPEC 12: larger default text (was 15 at 1.2).
        assert_eq!(d.font.size, 17.0);
        assert_eq!(d.font.line_height, 1.3);
        assert_eq!(d.padding, 4.0);
        assert_eq!(d.scrollback_lines, 10_000);
        assert_eq!(d.cursor.shape, CursorShapeConfig::Block);
        assert!(!d.cursor.blink);
        assert_eq!(d.theme, "xlr8 Dark");
        assert!(d.behavior.paste_warn_multiline);
        assert!(d.behavior.copy_on_select);
        assert_eq!(
            d.behavior.word_separators,
            alacritty_terminal::term::SEMANTIC_ESCAPE_CHARS
        );
    }

    #[test]
    fn builtin_box_drawing_defaults_on_and_parses() {
        assert!(Config::default().font.builtin_box_drawing);
        let (cfg, warnings) = parse(r#"{ "font": { "builtin_box_drawing": false } }"#);
        assert!(!cfg.font.builtin_box_drawing);
        assert!(warnings.is_empty(), "{warnings:?}");
        let (cfg, warnings) = parse(r#"{ "font": { "builtin_box_drawing": "no" } }"#);
        assert!(cfg.font.builtin_box_drawing);
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].path, "font.builtin_box_drawing");
    }

    #[test]
    fn schema_and_version_keys_need_no_warning() {
        let (_, warnings) = parse(r#"{ "$schema": "./config.schema.json", "version": 1 }"#);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn wrong_type_uses_field_default_and_keeps_the_rest() {
        let (cfg, warnings) =
            parse(r#"{ "font": { "size": "big", "line_height": 1.5 }, "padding": 8 }"#);
        assert_eq!(cfg.font.size, 17.0);
        assert_eq!(cfg.font.line_height, 1.5);
        assert_eq!(cfg.padding, 8.0);
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].path, "font.size");
    }

    #[test]
    fn out_of_range_is_clamped() {
        let (cfg, warnings) = parse(r#"{ "font": { "size": 500 } }"#);
        assert_eq!(cfg.font.size, 72.0);
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].path, "font.size");

        let (cfg, warnings) =
            parse(r#"{ "scrollback_lines": -5, "ui_scale": 9, "font": { "weight": 50 } }"#);
        assert_eq!(cfg.scrollback_lines, 0);
        assert_eq!(cfg.ui_scale, 3.0);
        assert_eq!(cfg.font.weight, 100);
        assert_eq!(warnings.len(), 3);
    }

    #[test]
    fn fractional_integer_is_a_type_error() {
        let (cfg, warnings) = parse(r#"{ "scrollback_lines": 10.5 }"#);
        assert_eq!(cfg.scrollback_lines, 10_000);
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn unknown_key_is_ignored_with_warning() {
        let (cfg, warnings) = parse(r#"{ "fnot": 1, "cursor": { "shape": "beam", "colour": 2 } }"#);
        assert_eq!(cfg.cursor.shape, CursorShapeConfig::Beam);
        let paths: Vec<_> = warnings.iter().map(|w| w.path.as_str()).collect();
        assert_eq!(paths, ["fnot", "cursor.colour"]);
    }

    #[test]
    fn bad_enum_value_warns() {
        let (cfg, warnings) = parse(r#"{ "behavior": { "option_as_meta": "middle" } }"#);
        assert_eq!(cfg.behavior.option_as_meta, OptionAsMeta::None);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].message.contains("\"none\""), "{}", warnings[0]);
    }

    #[test]
    fn appearance_overrides_parse_and_wrong_colors_warn() {
        let (cfg, warnings) = parse(
            r##"{ "appearance": { "dark": { "surface": "#141414", "accent": "azul", "fill": null },
                  "light": {} } }"##,
        );
        assert_eq!(cfg.appearance.dark.surface, theme::Rgb::parse("#141414"));
        assert_eq!(cfg.appearance.dark.accent, None);
        let (shaped, shape_warnings) = parse(
            r#"{ "appearance": { "density": "compact", "corner_radius": 0, "ui_font_size": 30 } }"#,
        );
        let shape = shaped.appearance.shape();
        assert!(shape.compact);
        assert_eq!((shape.radius, shape.font_size), (0.0, 18.0));
        assert!(warned(&shape_warnings, "appearance.ui_font_size"));
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warned(&warnings, "appearance.dark.accent"));
    }

    #[test]
    fn layout_panels_status_bar_and_mosaic_parse() {
        let (cfg, warnings) = parse(
            r#"{ "layout": { "panels": { "files": "right" },
                  "status_bar": { "visible": false, "items": ["branch", "clock", "branch"] },
                  "mosaic": { "gap": 40, "pane_headers": false, "focus_border": false } } }"#,
        );
        assert_eq!(cfg.layout.panels.files, PanelSide::Right);
        assert_eq!(cfg.layout.panels.sessions, PanelSide::Left);
        assert!(!cfg.layout.status_bar.visible);
        assert_eq!(cfg.layout.status_bar.items, [StatusItem::Branch]);
        assert_eq!(cfg.layout.mosaic.gap, 16.0);
        assert!(!cfg.layout.mosaic.pane_headers && !cfg.layout.mosaic.focus_border);
        for path in [
            "layout.status_bar.items[1]",
            "layout.status_bar.items[2]",
            "layout.mosaic.gap",
        ] {
            assert!(warned(&warnings, path), "{path}: {warnings:?}");
        }
        assert_eq!(warnings.len(), 3, "{warnings:?}");
    }

    #[test]
    fn section_of_wrong_type_uses_defaults() {
        let (cfg, warnings) = parse(r#"{ "font": 12 }"#);
        assert_eq!(cfg.font, FontConfig::default());
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn root_must_be_an_object() {
        let (cfg, warnings) = parse("[]");
        assert_eq!(cfg, Config::default());
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn syntax_error_has_line_and_column() {
        let text = "{\n  \"padding\": 4,\n  \"theme\" \"x\"\n}";
        let err = parse_config(text, &mut Vec::new()).expect_err("syntax error");
        let ConfigError::Syntax {
            line,
            column,
            message,
            ..
        } = ConfigError::syntax(PathBuf::from("config.json"), &err)
        else {
            panic!("expected a syntax error");
        };
        assert_eq!(line, 3);
        assert!(column > 0);
        assert!(!message.contains("at line"), "{message}");
    }

    #[test]
    fn newer_version_loads_with_warning() {
        let (cfg, warnings) = parse(r#"{ "version": 99, "padding": 10 }"#);
        assert_eq!(cfg.padding, 10.0);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].message.contains("written by a newer xlr8"));
    }

    #[test]
    fn migration_chain_runs_from_document_version() {
        fn v1_to_v2(mut v: Value) -> Value {
            v["migrated"] = Value::from(true);
            v["version"] = Value::from(2);
            v
        }
        let migrations: &[fn(Value) -> Value] = &[v1_to_v2];
        let out = migrate(serde_json::json!({}), 2, migrations, &mut Vec::new());
        assert_eq!(out["migrated"], true);
        let out = migrate(
            serde_json::json!({ "version": 2 }),
            2,
            migrations,
            &mut Vec::new(),
        );
        assert!(out.get("migrated").is_none());
    }

    #[test]
    fn keybindings_split_general_and_os_sections() {
        let (cfg, warnings) = parse(
            r#"{ "keybindings": {
                "open_search": "ctrl+f",
                "copy": null,
                "paste": 3,
                "macos": { "open_search": "cmd+f" },
                "linux": "nope"
            } }"#,
        );
        let kb = &cfg.keybindings;
        assert_eq!(kb.all.get("open_search"), Some(&Some("ctrl+f".to_owned())));
        assert_eq!(kb.all.get("copy"), Some(&None));
        assert!(!kb.all.contains_key("paste"));
        assert!(!kb.all.contains_key("macos"));
        assert_eq!(kb.macos.get("open_search"), Some(&Some("cmd+f".to_owned())));
        assert!(kb.linux.is_empty());
        let paths: Vec<_> = warnings.iter().map(|w| w.path.as_str()).collect();
        assert_eq!(paths, ["keybindings.linux", "keybindings.paste"]);
    }

    #[test]
    fn config_doc_examples_parse_without_warnings() {
        // Complete config.json examples (objects); fragments and the export
        // bundle sketch are skipped.
        let mut checked = 0;
        for block in theme::tests::doc_json_blocks("configuration.md") {
            if block.contains("\"format\"") || !block.trim_start().starts_with('{') {
                continue;
            }
            let mut warnings = Vec::new();
            parse_config(&block, &mut warnings).expect("valid JSON");
            assert!(warnings.is_empty(), "{block}\n{warnings:?}");
            checked += 1;
        }
        assert!(checked >= 2);
    }

    #[test]
    fn spec_example_parses_without_warnings() {
        let (cfg, warnings) = parse(
            r#"{
              "$schema": "./config.schema.json",
              "version": 1,
              "font": {"family": "JetBrains Mono", "size": 14, "line_height": 1.25},
              "theme": "Catppuccin Mocha",
              "behavior": {"copy_on_select": false},
              "keybindings": {
                "open_search": "ctrl+f",
                "macos": {"open_search": "cmd+f"}
              }
            }"#,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(cfg.font.family.as_deref(), Some("JetBrains Mono"));
        assert_eq!(cfg.font.size, 14.0);
        assert_eq!(cfg.theme, "Catppuccin Mocha");
        assert!(!cfg.behavior.copy_on_select);
    }

    fn temp_paths(tag: &str) -> Paths {
        let dir = std::env::temp_dir().join(format!(
            "xlr8-test-{tag}-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        Paths {
            config_dir: dir.join("config"),
            data_dir: dir.join("data"),
        }
    }

    #[test]
    fn load_startup_without_paths_is_defaults() {
        let (settings, warnings) = load_startup(None);
        assert_eq!(settings, Settings::default());
        assert!(warnings.is_empty());
    }

    /// SPEC 04 budget: startup without a config directory costs < 5 ms.
    /// Run with `cargo test --release -- --ignored config_startup_perf`.
    #[test]
    #[ignore = "timing; run in release"]
    fn config_startup_perf() {
        let paths = temp_paths("perf");
        // The first call is the one startup pays (cold: nothing parsed yet).
        let started = std::time::Instant::now();
        let (settings, warnings) = load_startup(Some(&paths));
        let first = started.elapsed();
        assert!(warnings.is_empty());
        assert_eq!(settings.theme.name, DEFAULT_THEME);
        let mut samples: Vec<_> = (0..20)
            .map(|_| {
                let t = std::time::Instant::now();
                let _ = load_startup(Some(&paths));
                t.elapsed()
            })
            .collect();
        samples.sort();
        println!(
            "config_startup_perf: first {first:?}, median {:?}, max {:?}",
            samples[samples.len() / 2],
            samples[samples.len() - 1]
        );
        assert!(
            first < std::time::Duration::from_millis(5),
            "load_startup took {first:?}"
        );
    }

    #[test]
    fn load_startup_without_config_dir_is_defaults() {
        let paths = temp_paths("no-config");
        let (settings, warnings) = load_startup(Some(&paths));
        assert_eq!(settings, Settings::default());
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(!paths.config_dir.exists(), "startup must not create files");
    }

    #[test]
    fn load_startup_reads_config_and_user_theme() {
        let paths = temp_paths("startup");
        std::fs::create_dir_all(paths.themes_dir()).expect("create dirs");
        std::fs::write(paths.config_file(), r#"{ "theme": "Mine", "padding": 8 }"#)
            .expect("write config");
        std::fs::write(
            paths.themes_dir().join("mine.json"),
            r##"{ "name": "Mine", "variant": "light", "background": "#fafafa" }"##,
        )
        .expect("write theme");
        let (settings, warnings) = load_startup(Some(&paths));
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(settings.config.padding, 8.0);
        assert_eq!(settings.theme.name, "Mine");
        assert_eq!(settings.theme.variant, Variant::Light);
        let _ = std::fs::remove_dir_all(paths.config_dir.parent().expect("parent"));
    }

    #[test]
    fn load_startup_with_syntax_error_uses_defaults_and_warns() {
        let paths = temp_paths("startup-syntax");
        std::fs::create_dir_all(&paths.config_dir).expect("create dirs");
        std::fs::write(paths.config_file(), "{ \"padding\": }").expect("write config");
        let (settings, warnings) = load_startup(Some(&paths));
        assert_eq!(settings, Settings::default());
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].message.contains("line 1"), "{}", warnings[0]);
        let _ = std::fs::remove_dir_all(paths.config_dir.parent().expect("parent"));
    }

    #[test]
    fn layout_defaults_and_valid_modes() {
        let d = Config::default();
        assert_eq!(d.layout.mode, LayoutMode::Both);
        assert_eq!(d.layout.sidebar_width, 240.0);
        assert!(d.layout.sidebar_open);

        for (name, expected) in [
            ("both", LayoutMode::Both),
            ("tabs", LayoutMode::Tabs),
            ("sidebar", LayoutMode::Sidebar),
        ] {
            let (cfg, warnings) = parse(&format!(
                r#"{{"layout": {{"mode": "{name}", "sidebar_width": 320, "sidebar_open": false}}}}"#
            ));
            assert!(warnings.is_empty(), "{name}: {warnings:?}");
            assert_eq!(cfg.layout.mode, expected);
            assert_eq!(cfg.layout.sidebar_width, 320.0);
            assert!(!cfg.layout.sidebar_open);
        }
    }

    #[test]
    fn layout_clamps_width_and_handles_invalid_values() {
        let (cfg, warnings) = parse(r#"{"layout": {"maximize_on_switch": "restore"}}"#);
        assert_eq!(cfg.layout.maximize_on_switch, MaximizeOnSwitch::Restore);
        assert!(warnings.is_empty(), "{warnings:?}");
        let (cfg, warnings) = parse(r#"{"layout": {"maximize_on_switch": "never"}}"#);
        assert_eq!(cfg.layout.maximize_on_switch, MaximizeOnSwitch::Keep);
        assert!(warned(&warnings, "layout.maximize_on_switch"));
        let (cfg, warnings) = parse(r#"{"layout": {"sidebar_width": 80}}"#);
        assert_eq!(cfg.layout.sidebar_width, 160.0);
        assert!(warned(&warnings, "layout.sidebar_width"));

        let (cfg, warnings) = parse(r#"{"layout": {"sidebar_width": 900}}"#);
        assert_eq!(cfg.layout.sidebar_width, 480.0);
        assert!(warned(&warnings, "layout.sidebar_width"));

        let (cfg, warnings) = parse(
            r#"{"layout": {"mode": "floating", "sidebar_width": "wide", "sidebar_open": 1, "extra": true}}"#,
        );
        assert_eq!(cfg.layout, LayoutConfig::default());
        for path in [
            "layout.mode",
            "layout.sidebar_width",
            "layout.sidebar_open",
            "layout.extra",
        ] {
            assert!(warned(&warnings, path), "{path}: {warnings:?}");
        }

        let (cfg, warnings) = parse(r#"{"layout": "tabs"}"#);
        assert_eq!(cfg.layout, LayoutConfig::default());
        assert!(warned(&warnings, "layout"));
    }

    #[test]
    fn load_reloads_layout_changes() {
        let paths = temp_paths("layout-reload");
        std::fs::create_dir_all(&paths.config_dir).expect("create dirs");
        std::fs::write(
            paths.config_file(),
            r#"{"layout": {"mode": "tabs", "sidebar_width": 200, "sidebar_open": false}}"#,
        )
        .expect("write config");
        let (first, warnings) = load(&paths).expect("load");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(first.config.layout.mode, LayoutMode::Tabs);
        assert_eq!(first.config.layout.sidebar_width, 200.0);
        assert!(!first.config.layout.sidebar_open);

        std::fs::write(
            paths.config_file(),
            r#"{"layout": {"mode": "sidebar", "sidebar_width": 300, "sidebar_open": true}}"#,
        )
        .expect("rewrite config");
        let (second, warnings) = load(&paths).expect("reload");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(second.config.layout.mode, LayoutMode::Sidebar);
        assert_eq!(second.config.layout.sidebar_width, 300.0);
        assert!(second.config.layout.sidebar_open);
        let _ = std::fs::remove_dir_all(paths.config_dir.parent().expect("parent"));
    }

    #[test]
    fn ui_and_window_defaults_and_valid_values() {
        let d = Config::default();
        assert_eq!(d.ui.animations, Animations::On);
        assert!(d.ui.smooth_scroll);
        assert!(!d.ui.smooth_cursor);
        assert_eq!(d.window.decorations, Decorations::Custom);
        for (name, expected) in [
            ("on", Animations::On),
            ("reduced", Animations::Reduced),
            ("off", Animations::Off),
        ] {
            let (cfg, warnings) = parse(&format!(r#"{{"ui": {{"animations": "{name}"}}}}"#));
            assert_eq!(cfg.ui.animations, expected);
            assert!(warnings.is_empty(), "{warnings:?}");
        }
        let (cfg, warnings) = parse(
            r#"{"ui": {"smooth_scroll": false, "smooth_cursor": true}, "window": {"decorations": "native"}}"#,
        );
        assert!(!cfg.ui.smooth_scroll);
        assert!(cfg.ui.smooth_cursor);
        assert_eq!(cfg.window.decorations, Decorations::Native);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn ui_and_window_handle_invalid_values() {
        let (cfg, warnings) = parse(
            r#"{"ui": {"animations": "fast", "smooth_scroll": "yes", "smooth_cursor": 1, "extra": 0}, "window": {"decorations": "none", "extra": 0}}"#,
        );
        assert_eq!(cfg.ui, UiConfig::default());
        assert_eq!(cfg.window, WindowConfig::default());
        for path in [
            "ui.animations",
            "ui.smooth_scroll",
            "ui.smooth_cursor",
            "ui.extra",
            "window.decorations",
            "window.extra",
        ] {
            assert!(warned(&warnings, path), "{path}: {warnings:?}");
        }
        let (cfg, warnings) = parse(r#"{"ui": "off", "window": true}"#);
        assert_eq!(cfg.ui, UiConfig::default());
        assert_eq!(cfg.window, WindowConfig::default());
        assert!(warned(&warnings, "ui"));
        assert!(warned(&warnings, "window"));
    }

    #[test]
    fn ui_and_window_round_trip_through_serde() {
        let mut cfg = Config::default();
        cfg.ui.animations = Animations::Reduced;
        cfg.window.decorations = Decorations::Native;
        let json = serde_json::to_string(&cfg).expect("serialize");
        assert!(json.contains(r#""animations":"reduced""#), "{json}");
        assert!(json.contains(r#""decorations":"native""#), "{json}");
        let (back, warnings) = parse(&json);
        assert_eq!(back, cfg);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn blocks_and_editor_defaults_and_valid_values() {
        let d = Config::default();
        assert!(d.blocks.enabled);
        assert!(d.editor.submit_on_enter);
        assert_eq!(d.editor.max_height_lines, 8);
        assert!(d.editor.auto_close_quotes);

        let (cfg, warnings) = parse(
            r#"{"blocks": {"enabled": false}, "editor": {"submit_on_enter": false, "max_height_lines": 16, "auto_close_quotes": false}}"#,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(!cfg.blocks.enabled);
        assert!(!cfg.editor.submit_on_enter);
        assert_eq!(cfg.editor.max_height_lines, 16);
        assert!(!cfg.editor.auto_close_quotes);
    }

    #[test]
    fn blocks_and_editor_clamps_and_handles_invalid_values() {
        let (cfg, warnings) = parse(r#"{"editor": {"max_height_lines": 1}}"#);
        assert_eq!(cfg.editor.max_height_lines, 2);
        assert!(warned(&warnings, "editor.max_height_lines"));

        let (cfg, warnings) = parse(r#"{"editor": {"max_height_lines": 64}}"#);
        assert_eq!(cfg.editor.max_height_lines, 32);
        assert!(warned(&warnings, "editor.max_height_lines"));

        let (cfg, warnings) = parse(
            r#"{"blocks": {"enabled": "yes", "extra": 1}, "editor": {"submit_on_enter": 0, "max_height_lines": "tall", "auto_close_quotes": "no", "extra": true}}"#,
        );
        assert_eq!(cfg.blocks, BlocksConfig::default());
        assert_eq!(cfg.editor, EditorConfig::default());
        for path in [
            "blocks.enabled",
            "blocks.extra",
            "editor.submit_on_enter",
            "editor.max_height_lines",
            "editor.auto_close_quotes",
            "editor.extra",
        ] {
            assert!(warned(&warnings, path), "{path}: {warnings:?}");
        }

        let (cfg, warnings) = parse(r#"{"blocks": true, "editor": 8}"#);
        assert_eq!(cfg.blocks, BlocksConfig::default());
        assert_eq!(cfg.editor, EditorConfig::default());
        assert!(warned(&warnings, "blocks"));
        assert!(warned(&warnings, "editor"));
    }

    #[test]
    fn load_reloads_blocks_and_editor_changes() {
        let paths = temp_paths("blocks-editor-reload");
        std::fs::create_dir_all(&paths.config_dir).expect("create dirs");
        std::fs::write(
            paths.config_file(),
            r#"{"blocks": {"enabled": false}, "editor": {"submit_on_enter": false, "max_height_lines": 12}}"#,
        )
        .expect("write config");
        let (first, warnings) = load(&paths).expect("load");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(!first.config.blocks.enabled);
        assert!(!first.config.editor.submit_on_enter);
        assert_eq!(first.config.editor.max_height_lines, 12);

        std::fs::write(
            paths.config_file(),
            r#"{"blocks": {"enabled": true}, "editor": {"submit_on_enter": true, "max_height_lines": 6}}"#,
        )
        .expect("rewrite config");
        let (second, warnings) = load(&paths).expect("reload");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(second.config.blocks.enabled);
        assert!(second.config.editor.submit_on_enter);
        assert_eq!(second.config.editor.max_height_lines, 6);
        let _ = std::fs::remove_dir_all(paths.config_dir.parent().expect("parent"));
    }

    #[test]
    fn session_browser_notifications_defaults_and_valid_values() {
        let d = Config::default();
        assert_eq!(
            d.session,
            SessionConfig {
                restore: true,
                max_lines_per_tab: 5_000,
                max_save_delay_secs: 10,
                confirm_close: ConfirmClose::Never,
                close_timeout_ms: 1_500,
            }
        );
        assert!(d.browser.detect_ports);
        assert!(d.browser.embedded);
        assert!(!d.browser.open_on_detect);
        assert!(d.browser.reload_on_restart);
        assert!(d.browser.capture_console);
        assert_eq!(d.browser.search_url, DEFAULT_SEARCH_URL);
        assert_eq!(
            d.notifications,
            NotificationsConfig {
                enabled: true,
                osc: true,
                long_command_secs: 10,
            }
        );

        let (cfg, warnings) = parse(
            r#"{
                "session": {"restore": false, "max_lines_per_tab": 0,
                            "max_save_delay_secs": 30, "confirm_close": "running",
                            "close_timeout_ms": 3000},
                "browser": {"detect_ports": false, "embedded": false, "open_on_detect": true,
                            "reload_on_restart": false, "capture_console": false,
                            "search_url": "https://example.com/search?q=%s"},
                "notifications": {"enabled": false, "osc": false, "long_command_secs": 0}
            }"#,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(!cfg.session.restore);
        assert_eq!(cfg.session.max_lines_per_tab, 0);
        assert_eq!(cfg.session.max_save_delay_secs, 30);
        assert_eq!(cfg.session.confirm_close, ConfirmClose::Running);
        assert_eq!(cfg.session.close_timeout_ms, 3_000);
        assert!(!cfg.browser.detect_ports);
        assert!(!cfg.browser.embedded);
        assert!(cfg.browser.open_on_detect);
        assert!(!cfg.browser.reload_on_restart);
        assert!(!cfg.browser.capture_console);
        assert_eq!(cfg.browser.search_url, "https://example.com/search?q=%s");
        assert!(!cfg.notifications.enabled);
        assert!(!cfg.notifications.osc);
        assert_eq!(cfg.notifications.long_command_secs, 0);

        let (cfg, _) = parse(r#"{"session": {"confirm_close": "always"}}"#);
        assert_eq!(cfg.session.confirm_close, ConfirmClose::Always);
    }

    #[test]
    fn session_browser_notifications_clamp_with_warnings() {
        let (cfg, warnings) = parse(
            r#"{
                "session": {"max_lines_per_tab": 99999, "max_save_delay_secs": 1,
                            "close_timeout_ms": 20000},
                "notifications": {"long_command_secs": 7200}
            }"#,
        );
        assert_eq!(cfg.session.max_lines_per_tab, 50_000);
        assert_eq!(cfg.session.max_save_delay_secs, 2);
        assert_eq!(cfg.session.close_timeout_ms, 10_000);
        assert_eq!(cfg.notifications.long_command_secs, 3_600);
        for path in [
            "session.max_lines_per_tab",
            "session.max_save_delay_secs",
            "session.close_timeout_ms",
            "notifications.long_command_secs",
        ] {
            assert!(warned(&warnings, path), "{path}: {warnings:?}");
        }

        let (cfg, _) = parse(r#"{"session": {"close_timeout_ms": 100}}"#);
        assert_eq!(cfg.session.close_timeout_ms, 500);

        let (cfg, warnings) = parse(
            r#"{
                "session": {"restore": "yes", "confirm_close": "sometimes", "extra": 1},
                "browser": {"detect_ports": 1},
                "notifications": {"osc": null}
            }"#,
        );
        assert_eq!(cfg.session, SessionConfig::default());
        assert_eq!(cfg.browser, BrowserConfig::default());
        assert_eq!(cfg.notifications, NotificationsConfig::default());
        for path in [
            "session.restore",
            "session.confirm_close",
            "session.extra",
            "browser.detect_ports",
            "notifications.osc",
        ] {
            assert!(warned(&warnings, path), "{path}: {warnings:?}");
        }

        let (cfg, warnings) = parse(r#"{"browser": {"search_url": "ftp://x/%s"}}"#);
        assert_eq!(cfg.browser.search_url, DEFAULT_SEARCH_URL);
        assert!(warned(&warnings, "browser.search_url"), "{warnings:?}");
        let (cfg, warnings) = parse(r#"{"browser": {"search_url": "https://x.com/"}}"#);
        assert_eq!(cfg.browser.search_url, DEFAULT_SEARCH_URL);
        assert!(warned(&warnings, "browser.search_url"), "{warnings:?}");

        let (cfg, warnings) = parse(r#"{"session": [], "browser": false}"#);
        assert_eq!(cfg.session, SessionConfig::default());
        assert_eq!(cfg.browser, BrowserConfig::default());
        assert!(warned(&warnings, "session") && warned(&warnings, "browser"));
    }

    #[test]
    fn history_defaults_and_valid_values() {
        let d = Config::default();
        assert!(d.history.enabled);
        assert_eq!(d.history.max_entries, 10_000);

        let (cfg, warnings) = parse(r#"{"history": {"enabled": false, "max_entries": 500}}"#);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(!cfg.history.enabled);
        assert_eq!(cfg.history.max_entries, 500);
    }

    #[test]
    fn history_clamps_and_handles_invalid_values() {
        let (cfg, warnings) = parse(r#"{"history": {"max_entries": 5}}"#);
        assert_eq!(cfg.history.max_entries, 100);
        assert!(warned(&warnings, "history.max_entries"));

        let (cfg, warnings) = parse(r#"{"history": {"max_entries": 1000000}}"#);
        assert_eq!(cfg.history.max_entries, 100_000);
        assert!(warned(&warnings, "history.max_entries"));

        let (cfg, warnings) =
            parse(r#"{"history": {"enabled": "no", "max_entries": 1.5, "extra": 1}}"#);
        assert_eq!(cfg.history, HistoryConfig::default());
        for path in ["history.enabled", "history.max_entries", "history.extra"] {
            assert!(warned(&warnings, path), "{path}: {warnings:?}");
        }

        let (cfg, warnings) = parse(r#"{"history": false}"#);
        assert_eq!(cfg.history, HistoryConfig::default());
        assert!(warned(&warnings, "history"));
    }

    #[test]
    fn load_reloads_history_changes() {
        let paths = temp_paths("history-reload");
        std::fs::create_dir_all(&paths.config_dir).expect("create dirs");
        std::fs::write(
            paths.config_file(),
            r#"{"history": {"enabled": false, "max_entries": 2000}}"#,
        )
        .expect("write config");
        let (first, warnings) = load(&paths).expect("load");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(!first.config.history.enabled);
        assert_eq!(first.config.history.max_entries, 2000);

        std::fs::write(paths.config_file(), r#"{"history": {"max_entries": 300}}"#)
            .expect("rewrite config");
        let (second, warnings) = load(&paths).expect("reload");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(second.config.history.enabled);
        assert_eq!(second.config.history.max_entries, 300);
        let _ = std::fs::remove_dir_all(paths.config_dir.parent().expect("parent"));
    }

    #[test]
    fn source_control_defaults() {
        let d = Config::default().source_control;
        assert_eq!(d.auto_fetch_minutes, 0);
        assert!(d.confirm_discard);
        assert_eq!(d.smart_commit, SmartCommit::Ask);
        assert_eq!(d.graph_page_size, 200);
        assert_eq!(d.ai.model, "");
        assert_eq!(d.ai.max_diff_kb, 60);
        assert_eq!(d.ai.recent_commits, 10);
        assert_eq!(d.ai.system_prompt, None);

        let (cfg, warnings) = parse(r#"{"source_control": {}}"#);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(cfg.source_control, SourceControlConfig::default());
    }

    #[test]
    fn source_control_parses_valid_values() {
        let (cfg, warnings) = parse(
            r#"{"source_control": {
                "auto_fetch_minutes": 15, "confirm_discard": false,
                "smart_commit": "always", "graph_page_size": 500,
                "ai": {"model": " openai/gpt-4o-mini ", "max_diff_kb": 128,
                       "recent_commits": 0, "system_prompt": "Be terse."}
            }}"#,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let sc = cfg.source_control;
        assert_eq!(sc.auto_fetch_minutes, 15);
        assert!(!sc.confirm_discard);
        assert_eq!(sc.smart_commit, SmartCommit::Always);
        assert_eq!(sc.graph_page_size, 500);
        assert_eq!(sc.ai.model, "openai/gpt-4o-mini");
        assert_eq!(sc.ai.max_diff_kb, 128);
        assert_eq!(sc.ai.recent_commits, 0);
        assert_eq!(sc.ai.system_prompt.as_deref(), Some("Be terse."));

        let (cfg, _) = parse(r#"{"source_control": {"smart_commit": "never"}}"#);
        assert_eq!(cfg.source_control.smart_commit, SmartCommit::Never);
        let (cfg, _) = parse(r#"{"source_control": {"ai": {"system_prompt": null}}}"#);
        assert_eq!(cfg.source_control.ai.system_prompt, None);
    }

    #[test]
    fn source_control_clamps_with_warnings() {
        let (cfg, warnings) = parse(
            r#"{"source_control": {
                "auto_fetch_minutes": 5000, "graph_page_size": 10,
                "ai": {"max_diff_kb": 1, "recent_commits": 99}
            }}"#,
        );
        let sc = cfg.source_control;
        assert_eq!(sc.auto_fetch_minutes, 1_440);
        assert_eq!(sc.graph_page_size, 50);
        assert_eq!(sc.ai.max_diff_kb, 4);
        assert_eq!(sc.ai.recent_commits, 50);
        for path in [
            "source_control.auto_fetch_minutes",
            "source_control.graph_page_size",
            "source_control.ai.max_diff_kb",
            "source_control.ai.recent_commits",
        ] {
            assert!(warned(&warnings, path), "{path}: {warnings:?}");
        }

        let (cfg, _) =
            parse(r#"{"source_control": {"graph_page_size": 9000, "ai": {"max_diff_kb": 4096}}}"#);
        assert_eq!(cfg.source_control.graph_page_size, 2_000);
        assert_eq!(cfg.source_control.ai.max_diff_kb, 512);
    }

    #[test]
    fn source_control_invalid_values_fall_back() {
        let (cfg, warnings) = parse(
            r#"{"source_control": {
                "auto_fetch_minutes": "often", "confirm_discard": 1,
                "smart_commit": "maybe", "graph_page_size": 1.5, "extra": true,
                "ai": {"model": 3, "system_prompt": [], "api_key": "sk-x"}
            }}"#,
        );
        assert_eq!(cfg.source_control, SourceControlConfig::default());
        for path in [
            "source_control.auto_fetch_minutes",
            "source_control.confirm_discard",
            "source_control.smart_commit",
            "source_control.graph_page_size",
            "source_control.extra",
            "source_control.ai.model",
            "source_control.ai.system_prompt",
            "source_control.ai.api_key",
        ] {
            assert!(warned(&warnings, path), "{path}: {warnings:?}");
        }

        let (cfg, warnings) = parse(r#"{"source_control": {"ai": "x"}}"#);
        assert_eq!(cfg.source_control.ai, AiConfig::default());
        assert!(warned(&warnings, "source_control.ai"), "{warnings:?}");
        let (cfg, warnings) = parse(r#"{"source_control": false}"#);
        assert_eq!(cfg.source_control, SourceControlConfig::default());
        assert!(warned(&warnings, "source_control"), "{warnings:?}");
    }

    #[test]
    fn source_control_round_trips_through_serde() {
        let mut cfg = Config::default();
        cfg.source_control.smart_commit = SmartCommit::Never;
        cfg.source_control.ai.model = "x/y".to_owned();
        cfg.source_control.ai.system_prompt = Some("p".to_owned());
        let text = serde_json::to_string(&cfg).expect("serialize");
        assert!(text.contains(r#""smart_commit":"never""#), "{text}");
        let (back, warnings) = parse(&text);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(back.source_control, cfg.source_control);
    }

    #[test]
    fn editor_font_defaults_follow_the_terminal_and_clamp() {
        let editor = parse("{}").0.code_editor;
        assert_eq!((editor.font_size, editor.line_height), (None, 1.5));
        assert_eq!(editor.font_px(16.0), 14.0);
        assert_eq!(editor.font_px(10.0), 9.0);
        let editor = parse(r#"{ "code_editor": { "font_size": 40, "line_height": 3 } }"#)
            .0
            .code_editor;
        assert_eq!((editor.font_size, editor.line_height), (Some(32.0), 2.0));
        assert_eq!(editor.font_px(16.0), 32.0);
    }

    #[test]
    fn code_editor_defaults_clamp_and_round_trip() {
        let (cfg, warnings) = parse("{}");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(cfg.code_editor, CodeEditorConfig::default());
        assert_eq!(cfg.code_editor.tab_size, 4);
        assert!(cfg.code_editor.insert_spaces);
        assert!(cfg.code_editor.auto_close_brackets);
        assert!(cfg.code_editor.auto_close_tags);
        assert!(cfg.code_editor.color_swatches);
        assert!(!cfg.code_editor.auto_save);
        assert_eq!(cfg.code_editor.auto_save_delay_ms, 1000);
        assert!(!cfg.code_editor.trim_trailing_whitespace);
        assert!(cfg.code_editor.confirm_trash);
        assert!(cfg.code_editor.local_validation);
        assert!(cfg.code_editor.lint_on_save);
        assert!(!cfg.code_editor.format_on_save);
        assert!(cfg.code_editor.word_completions);
        assert!(cfg.code_editor.linters.is_empty());
        assert!(cfg.code_editor.formatters.is_empty());

        let (custom, warnings) = parse(
            r#"{
                "code_editor": {
                    "local_validation": false,
                    "lint_on_save": false,
                    "format_on_save": true,
                    "word_completions": false,
                    "linters": {
                        "rs": { "command": "cargo", "args": ["clippy", "--message-format=json"], "format": "cargo" }
                    },
                    "formatters": {
                        "sh": { "command": "shfmt", "args": ["-filename", "{file}"] }
                    }
                }
            }"#,
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(!custom.code_editor.local_validation);
        assert!(!custom.code_editor.lint_on_save);
        assert!(custom.code_editor.format_on_save);
        assert!(!custom.code_editor.word_completions);
        assert_eq!(custom.code_editor.linters["rs"].command, "cargo");
        assert_eq!(
            custom.code_editor.linters["rs"].format,
            LinterOutputFormat::Cargo
        );
        assert_eq!(custom.code_editor.formatters["sh"].command, "shfmt");

        let (clamped, warnings) =
            parse(r#"{"code_editor": {"tab_size": 0, "auto_save_delay_ms": 50, "extra": 1}}"#);
        assert_eq!(clamped.code_editor.tab_size, 1);
        assert_eq!(clamped.code_editor.auto_save_delay_ms, 300);
        assert!(warned(&warnings, "code_editor.tab_size"));
        assert!(warned(&warnings, "code_editor.auto_save_delay_ms"));
        assert!(warned(&warnings, "code_editor.extra"));

        let (high, _) = parse(r#"{"code_editor": {"tab_size": 99, "auto_save_delay_ms": 999999}}"#);
        assert_eq!(high.code_editor.tab_size, 8);
        assert_eq!(high.code_editor.auto_save_delay_ms, 10_000);
    }

    #[test]
    fn remote_is_off_and_its_ports_are_clamped() {
        let (cfg, warnings) = parse("{}");
        assert_eq!(cfg.remote, RemoteConfig::default());
        assert!(!cfg.remote.enabled);
        assert!(warnings.is_empty());
        let (cfg, warnings) =
            parse(r#"{"remote": {"enabled": true, "local_port": 80, "https_port": 70000}}"#);
        assert!(cfg.remote.enabled);
        assert_eq!(cfg.remote.local_port, 1024);
        assert_eq!(cfg.remote.https_port, 65535);
        assert!(warned(&warnings, "remote.local_port"), "{warnings:?}");
    }
}
