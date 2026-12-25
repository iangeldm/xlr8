//! Registry of every `config.json` option shown in the settings screen
//! (SPEC 10). It drives the pages and the settings search; a test checks it
//! against `config_schema()` so a new `Config` key cannot ship without its
//! control.

use crate::config::MOSAIC_GAP_RANGE;
use crate::config::appearance::{CORNER_RADIUS_RANGE, OPACITY_RANGE};
use crate::config::{
    AI_MAX_DIFF_KB_RANGE, AI_RECENT_COMMITS_RANGE, AREA_ZOOM_RANGE, AUTO_FETCH_MINUTES_RANGE,
    CODE_EDITOR_AUTO_SAVE_DELAY_RANGE, CODE_EDITOR_FONT_SIZE_RANGE, CODE_EDITOR_TAB_SIZE_RANGE,
    EDITOR_MAX_HEIGHT_RANGE, FONT_SIZE_RANGE, GRAPH_PAGE_SIZE_RANGE, HISTORY_MAX_ENTRIES_RANGE,
    LINE_HEIGHT_RANGE, LONG_COMMAND_SECS_RANGE, PADDING_RANGE, REMOTE_HTTPS_PORT_RANGE,
    REMOTE_LOCAL_PORT_RANGE, SCROLLBACK_RANGE, SESSION_CLOSE_TIMEOUT_RANGE,
    SESSION_MAX_LINES_RANGE, SESSION_MAX_SAVE_DELAY_RANGE, SIDEBAR_WIDTH_RANGE, TOOLS_WIDTH_RANGE,
    UI_SCALE_RANGE, WEIGHT_RANGE,
};
use crate::extensions::{ExtensionId, ExtensionSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsPage {
    Appearance,
    Themes,
    /// Colors, shape, panels, status bar and mosaic (SPEC 27).
    Customize,
    Terminal,
    Profiles,
    /// SSH hosts (SPEC 36).
    Ssh,
    Layout,
    /// File explorer, diff and external editor (SPEC 13).
    Files,
    /// Optional language servers (LSP) and linters managed on demand (SPEC 26).
    Extensions,
    /// Restore, closing, browser preview and notifications (SPEC 14).
    Session,
    /// Source Control and AI commit messages (SPEC 17).
    SourceControl,
    /// API client limits (SPEC 28).
    Api,
    #[cfg(feature = "sql")]
    /// SQL client limits and connections (SPEC 37).
    Sql,
    /// Terminal access from the phone (SPEC 29).
    Remote,
    Keybindings,
    History,
    ConfigJson,
    Advanced,
}

impl SettingsPage {
    /// Pages in the order of the category column.
    pub const ALL: [SettingsPage; 17 + cfg!(feature = "sql") as usize] = [
        SettingsPage::Appearance,
        SettingsPage::Themes,
        SettingsPage::Customize,
        SettingsPage::Terminal,
        SettingsPage::Profiles,
        SettingsPage::Ssh,
        SettingsPage::Layout,
        SettingsPage::Files,
        SettingsPage::Extensions,
        SettingsPage::Session,
        SettingsPage::SourceControl,
        SettingsPage::Api,
        #[cfg(feature = "sql")]
        SettingsPage::Sql,
        SettingsPage::Remote,
        SettingsPage::Keybindings,
        SettingsPage::History,
        SettingsPage::ConfigJson,
        SettingsPage::Advanced,
    ];

    /// The extension it belongs to (SPEC 42); `None`: the core.
    pub fn extension(self) -> Option<ExtensionId> {
        match self {
            SettingsPage::Ssh => Some(ExtensionId::Ssh),
            SettingsPage::Api => Some(ExtensionId::Api),
            #[cfg(feature = "sql")]
            SettingsPage::Sql => Some(ExtensionId::Sql),
            SettingsPage::Remote => Some(ExtensionId::Remote),
            _ => None,
        }
    }

    /// The pages to show with the extensions of `on`, in their order.
    pub fn shown(on: ExtensionSet) -> impl Iterator<Item = SettingsPage> {
        Self::ALL
            .into_iter()
            .filter(move |page| page.extension().is_none_or(|id| on.contains(id)))
    }

    pub fn title(self) -> &'static str {
        match self {
            SettingsPage::Appearance => "Appearance",
            SettingsPage::Themes => "Themes",
            SettingsPage::Customize => "Customize",
            SettingsPage::Terminal => "Terminal",
            SettingsPage::Profiles => "Profiles",
            SettingsPage::Ssh => "SSH",
            SettingsPage::Layout => "Layout",
            SettingsPage::Files => "Files",
            SettingsPage::Extensions => "Extensions",
            SettingsPage::Session => "Session",
            SettingsPage::SourceControl => "Source Control",
            SettingsPage::Api => "API",
            #[cfg(feature = "sql")]
            SettingsPage::Sql => "SQL",
            SettingsPage::Remote => "Remote",
            SettingsPage::Keybindings => "Keybindings",
            SettingsPage::History => "History",
            SettingsPage::ConfigJson => "config.json",
            SettingsPage::Advanced => "Advanced",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum FieldKind {
    Bool,
    Int {
        min: i64,
        max: i64,
        step: i64,
    },
    Float {
        min: f64,
        max: f64,
        step: f64,
        slider: bool,
    },
    /// A number or `null` (shown as «Auto»).
    OptFloat {
        min: f64,
        max: f64,
        step: f64,
    },
    Choice(&'static [&'static str]),
    Text,
    OptText, // empty = null
    FontFamily,
    Theme,
    Profile,   // default_profile
    Editor,    // external_editor.preferred: auto, detected editors, custom
    ReadOnly,  // version
    Composite, // profiles, keybindings: handled by their own page
    AiModel,   // source_control.ai.model: the OpenRouter model picker
}

pub struct FieldDesc {
    pub path: &'static str, // "font.size"
    pub page: SettingsPage,
    pub label: &'static str,
    pub help: &'static str,
    pub kind: FieldKind,
}

const fn int(range: (u64, u64), step: i64) -> FieldKind {
    FieldKind::Int {
        min: range.0 as i64,
        max: range.1 as i64,
        step,
    }
}

const fn float(range: (f32, f32), step: f64, slider: bool) -> FieldKind {
    FieldKind::Float {
        min: range.0 as f64,
        max: range.1 as f64,
        step,
        slider,
    }
}

use FieldKind::*;
use SettingsPage::*;

/// One entry per leaf key of `config.json`, in page order. `help` is the
/// key's doc-comment (checked by a test against the schema).
pub static FIELDS: &[FieldDesc] = &[
    // Appearance
    FieldDesc {
        path: "theme",
        page: Appearance,
        label: "Theme",
        help: "Name of the active theme (bundled or in `themes/`), case-insensitive.",
        kind: Theme,
    },
    FieldDesc {
        path: "font.family",
        page: Appearance,
        label: "Font family",
        help: "Installed font family; `null` uses the platform default (Cascadia Mono or Consolas on Windows, Menlo on macOS, monospace on Linux).",
        kind: FontFamily,
    },
    FieldDesc {
        path: "font.size",
        page: Appearance,
        label: "Font size",
        help: "Size in logical pixels.",
        kind: float(FONT_SIZE_RANGE, 0.5, false),
    },
    FieldDesc {
        path: "font.line_height",
        page: Appearance,
        label: "Line height",
        help: "Line height as a multiple of the font size.",
        kind: float(LINE_HEIGHT_RANGE, 0.05, true),
    },
    FieldDesc {
        path: "font.weight",
        page: Appearance,
        label: "Font weight",
        help: "Weight of regular text.",
        kind: int(WEIGHT_RANGE, 100),
    },
    FieldDesc {
        path: "font.bold_weight",
        page: Appearance,
        label: "Bold font weight",
        help: "Weight of bold text.",
        kind: int(WEIGHT_RANGE, 100),
    },
    FieldDesc {
        path: "font.builtin_box_drawing",
        page: Appearance,
        label: "Built-in box drawing",
        help: "Draw box drawing, block, mosaic, Braille and Powerline characters in code, sized to the cell; `false` uses the font's glyphs.",
        kind: Bool,
    },
    FieldDesc {
        path: "ui_scale",
        page: Appearance,
        label: "Interface scale",
        help: "Interface scale (validated and stored; used from xlr8 0.7).",
        kind: float(UI_SCALE_RANGE, 0.05, true),
    },
    FieldDesc {
        path: "padding",
        page: Appearance,
        label: "Padding",
        help: "Space between the window edge and the grid, in logical pixels.",
        kind: float(PADDING_RANGE, 1.0, true),
    },
    FieldDesc {
        path: "cursor.shape",
        page: Appearance,
        label: "Cursor shape",
        help: "Cursor shape.",
        kind: Choice(&["block", "beam", "underline"]),
    },
    FieldDesc {
        path: "cursor.blink",
        page: Appearance,
        label: "Blinking cursor",
        help: "Whether the cursor blinks.",
        kind: Bool,
    },
    FieldDesc {
        path: "ui.animations",
        page: Appearance,
        label: "Animations",
        help: "Interface animations: \"on\", \"reduced\" (only short fades) or \"off\" (everything instant).",
        kind: Choice(&["on", "reduced", "off"]),
    },
    FieldDesc {
        path: "ui.smooth_scroll",
        page: Appearance,
        label: "Smooth scrolling",
        help: "Animate wheel, page and block-to-block scrolling in pixels. New output never animates.",
        kind: Bool,
    },
    FieldDesc {
        path: "ui.smooth_cursor",
        page: Appearance,
        label: "Smooth cursor",
        help: "Slide the cursor to its new cell in the input editor and in classic mode.",
        kind: Bool,
    },
    FieldDesc {
        path: "ui.show_app_usage",
        page: Appearance,
        label: "App usage",
        help: "Show live CPU, GPU and RAM usage of the app in the status bar.",
        kind: Bool,
    },
    FieldDesc {
        path: "gpu.power_preference",
        page: Appearance,
        label: "GPU power preference",
        help: "Preferred GPU adapter (`\"low_power\"` or `\"high_performance\"`; restart required).",
        kind: Choice(&["low_power", "high_performance"]),
    },
    FieldDesc {
        path: "window.decorations",
        page: Appearance,
        label: "Title bar",
        help: "Title bar: \"custom\" (xlr8's own, with the tabs in it) or \"native\" (the system's). Ignored on macOS.",
        kind: Choice(&["custom", "native"]),
    },
    // Customize
    FieldDesc {
        path: "layout.maximize_on_switch",
        page: Customize,
        label: "Maximize on switch",
        help: "\"keep\" (default) keeps a maximized session maximized when another of its windows is focused or opened; \"restore\" goes back to the mosaic.",
        kind: Choice(&["keep", "restore"]),
    },
    FieldDesc {
        path: "appearance.dark",
        page: Customize,
        label: "Dark colors",
        help: "Color overrides applied to every dark theme.",
        kind: Composite,
    },
    FieldDesc {
        path: "appearance.light",
        page: Customize,
        label: "Light colors",
        help: "Color overrides applied to every light theme.",
        kind: Composite,
    },
    FieldDesc {
        path: "appearance.density",
        page: Customize,
        label: "Density",
        help: "\"normal\" or \"compact\" row and bar heights.",
        kind: Choice(&["normal", "compact"]),
    },
    FieldDesc {
        path: "appearance.corner_radius",
        page: Customize,
        label: "Corner radius",
        help: "Multiplier of the corner radii; 0 gives square corners.",
        kind: float(CORNER_RADIUS_RANGE, 0.1, true),
    },
    FieldDesc {
        path: "appearance.ui_font_size",
        page: Customize,
        label: "Interface text size",
        help: "Base size of the interface text in logical pixels; `null` is 13. The terminal and editor fonts are not affected.",
        kind: OptFloat {
            min: 11.0,
            max: 18.0,
            step: 0.5,
        },
    },
    FieldDesc {
        path: "appearance.opacity",
        page: Customize,
        label: "Background opacity",
        help: "Opacity of the window's background; the text stays opaque. Below 1 it needs a GPU driver that composites the window.",
        kind: float(OPACITY_RANGE, 0.05, true),
    },
    FieldDesc {
        path: "appearance.backdrop",
        page: Customize,
        label: "Background effect",
        help: "What a translucent window shows behind it: \"none\" the desktop as it is, \"blur\" blurred, \"mica\" tinted with the wallpaper (Windows 11; \"blur\" elsewhere).",
        kind: Choice(&["none", "blur", "mica"]),
    },
    FieldDesc {
        path: "layout.panels.sessions",
        page: Customize,
        label: "Sessions side",
        help: "Side of the Sessions panel.",
        kind: Choice(&["left", "right"]),
    },
    FieldDesc {
        path: "layout.panels.files",
        page: Customize,
        label: "Files side",
        help: "Side of the tools panel when it opens on Files.",
        kind: Choice(&["left", "right"]),
    },
    FieldDesc {
        path: "layout.panels.changes",
        page: Customize,
        label: "Changes side",
        help: "Side of the tools panel when it opens on Changes.",
        kind: Choice(&["left", "right"]),
    },
    FieldDesc {
        path: "layout.status_bar.visible",
        page: Customize,
        label: "Status bar",
        help: "Show the status bar; hidden, the windows take its height.",
        kind: Bool,
    },
    FieldDesc {
        path: "layout.status_bar.items",
        page: Customize,
        label: "Status bar items",
        help: "Pieces shown, in order: \"profile\" and \"cwd\" at the left; \"branch\" and \"activity\" at the right, the first one outermost.",
        kind: Composite,
    },
    FieldDesc {
        path: "layout.mosaic.gap",
        page: Customize,
        label: "Window gap",
        help: "Space between the windows and around them, in logical pixels.",
        kind: float(MOSAIC_GAP_RANGE, 1.0, true),
    },
    FieldDesc {
        path: "layout.mosaic.pane_headers",
        page: Customize,
        label: "Window headers",
        help: "Show each window's header (title, maximize, detach, close).",
        kind: Bool,
    },
    FieldDesc {
        path: "layout.mosaic.focus_border",
        page: Customize,
        label: "Focus border",
        help: "Draw a border around the focused window.",
        kind: Bool,
    },
    // Terminal
    FieldDesc {
        path: "scrollback_lines",
        page: Terminal,
        label: "Scrollback lines",
        help: "Lines of history kept above the screen.",
        kind: int(SCROLLBACK_RANGE, 1000),
    },
    FieldDesc {
        path: "default_profile",
        page: Terminal,
        label: "Default profile",
        help: "Name of the shell profile launched at startup (case-insensitive); `null` uses the platform default. `--profile` overrides it.",
        kind: Profile,
    },
    FieldDesc {
        path: "behavior.copy_on_select",
        page: Terminal,
        label: "Copy on select",
        help: "Copy the selection to the clipboard when the mouse button is released.",
        kind: Bool,
    },
    FieldDesc {
        path: "behavior.paste_warn_multiline",
        page: Terminal,
        label: "Warn on multiline paste",
        help: "Ask before pasting text with several lines.",
        kind: Bool,
    },
    FieldDesc {
        path: "behavior.word_separators",
        page: Terminal,
        label: "Word separators",
        help: "Characters that end a word on double-click selection.",
        kind: Text,
    },
    FieldDesc {
        path: "behavior.option_as_meta",
        page: Terminal,
        label: "Option as Meta (macOS only)",
        help: "Which Option keys act as Meta/Alt (macOS only; ignored elsewhere).",
        kind: Choice(&["none", "both", "left", "right"]),
    },
    FieldDesc {
        path: "blocks.enabled",
        page: Terminal,
        label: "Command blocks",
        help: "Enable command blocks and the built-in input editor for integrated shells.",
        kind: Bool,
    },
    FieldDesc {
        path: "editor.submit_on_enter",
        page: Terminal,
        label: "Enter submits",
        help: "When true, Enter submits and Shift+Enter inserts a newline; false inverts both.",
        kind: Bool,
    },
    FieldDesc {
        path: "editor.auto_close_quotes",
        page: Terminal,
        label: "Close quotes automatically",
        help: "`\"` and `'` close themselves in the input editor, and wrap the selection.",
        kind: Bool,
    },
    FieldDesc {
        path: "editor.max_height_lines",
        page: Terminal,
        label: "Editor max height (lines)",
        help: "Maximum visible lines before the editor scrolls internally (clamped to 2..=32).",
        kind: int(EDITOR_MAX_HEIGHT_RANGE, 1),
    },
    // Profiles
    FieldDesc {
        path: "profiles",
        page: Profiles,
        label: "Profiles",
        help: "Shell profiles. One with the name of a detected profile replaces it; `\"hidden\": true` hides it.",
        kind: Composite,
    },
    FieldDesc {
        path: "ssh.command",
        page: Ssh,
        label: "SSH program",
        help: "Path of the `ssh` program; `null` uses `ssh` from `PATH` (and the System32 one on Windows).",
        kind: OptText,
    },
    FieldDesc {
        path: "ssh.read_ssh_config",
        page: Ssh,
        label: "Read ~/.ssh/config",
        help: "`false`: do not read `~/.ssh/config`.",
        kind: Bool,
    },
    // Layout
    FieldDesc {
        path: "layout.mode",
        page: Layout,
        label: "Layout mode",
        help: "\"both\" (default), \"tabs\", or \"sidebar\".",
        kind: Choice(&["tabs", "sidebar", "both"]),
    },
    FieldDesc {
        path: "layout.sidebar_width",
        page: Layout,
        label: "Sidebar width",
        help: "Initial sidebar width in logical pixels (clamped to 160.0..=480.0).",
        kind: float(SIDEBAR_WIDTH_RANGE, 10.0, true),
    },
    FieldDesc {
        path: "layout.sidebar_open",
        page: Layout,
        label: "Sidebar open at startup",
        help: "Whether the sidebar starts open (used in \"both\" and \"sidebar\" modes).",
        kind: Bool,
    },
    FieldDesc {
        path: "layout.tools_width",
        page: Layout,
        label: "Tools panel width",
        help: "Initial width of the tools panel (Files, Source Control, Project, API and Browser) in logical pixels.",
        kind: float(TOOLS_WIDTH_RANGE, 20.0, true),
    },
    FieldDesc {
        path: "layout.sessions_zoom",
        page: Layout,
        label: "Sessions size",
        help: "Size of what the Sessions panel shows, over the interface's.",
        kind: float(AREA_ZOOM_RANGE, 0.05, true),
    },
    FieldDesc {
        path: "layout.tools_zoom",
        page: Layout,
        label: "Tools size",
        help: "Size of what the tools panel shows, over the interface's.",
        kind: float(AREA_ZOOM_RANGE, 0.05, true),
    },
    FieldDesc {
        path: "layout.content_zoom",
        page: Layout,
        label: "Content size",
        help: "Size of the content (terminals and files), over `font.size`.",
        kind: float(AREA_ZOOM_RANGE, 0.05, true),
    },
    // Files (SPEC 13)
    FieldDesc {
        path: "external_editor.preferred",
        page: Files,
        label: "External editor",
        help: "\"auto\" (the first detected editor), an editor id (\"vscode\", \"cursor\", \"zed\", \"sublime\", \"jetbrains:idea\", \"nvim\", \"vim\", \"helix\"…) or \"custom\" (uses `custom`).",
        kind: Editor,
    },
    FieldDesc {
        path: "external_editor.custom",
        page: Files,
        label: "Custom editor",
        help: "The editor used when `preferred` is \"custom\".",
        kind: Composite,
    },
    FieldDesc {
        path: "files.show_hidden",
        page: Files,
        label: "Show hidden files",
        help: "Show files and folders whose name starts with a dot.",
        kind: Bool,
    },
    FieldDesc {
        path: "files.respect_gitignore",
        page: Files,
        label: "Respect .gitignore",
        help: "Hide what `.gitignore`, `.ignore` and the git excludes list.",
        kind: Bool,
    },
    FieldDesc {
        path: "diff.default_view",
        page: Files,
        label: "Diff view",
        help: "\"auto\" (side by side when the view is at least 160 columns wide, inline otherwise), \"inline\" or \"side_by_side\".",
        kind: Choice(&["auto", "inline", "side_by_side"]),
    },
    // Code theme (SPEC 22): its cards live on the Themes page.
    FieldDesc {
        path: "code_editor.theme",
        page: Files,
        label: "Code theme",
        help: "Code theme of the editor and the diffs: \"xlr8\" (follows the app theme), \"One\", \"GitHub\", \"Tokyo Night\", \"Catppuccin\" or the name of a file in `code-themes/`.",
        kind: Composite,
    },
    // Code Editor (SPEC 18)
    FieldDesc {
        path: "code_editor.font_size",
        page: Files,
        label: "Editor font size",
        help: "Editor font size in logical pixels; `null` is the terminal's size minus 2, at least 9.",
        kind: OptFloat {
            min: CODE_EDITOR_FONT_SIZE_RANGE.0 as f64,
            max: CODE_EDITOR_FONT_SIZE_RANGE.1 as f64,
            step: 1.0,
        },
    },
    FieldDesc {
        path: "code_editor.line_height",
        page: Files,
        label: "Editor line height",
        help: "Editor line height as a multiple of its font size.",
        kind: float(LINE_HEIGHT_RANGE, 0.05, true),
    },
    FieldDesc {
        path: "code_editor.indent_guides",
        page: Files,
        label: "Indentation guides",
        help: "Draw a vertical guide per indentation level.",
        kind: Bool,
    },
    FieldDesc {
        path: "code_editor.word_wrap",
        page: Files,
        label: "Word wrap",
        help: "Wrap long lines to the window instead of scrolling sideways (`Alt+Z`).",
        kind: Bool,
    },
    FieldDesc {
        path: "code_editor.bracket_matching",
        page: Files,
        label: "Bracket matching",
        help: "Mark the bracket next to the cursor and its partner.",
        kind: Bool,
    },
    FieldDesc {
        path: "code_editor.folding",
        page: Files,
        label: "Code folding",
        help: "Offer folding of blocks, sections and indented lines.",
        kind: Bool,
    },
    // Markdown preview (SPEC 24)
    FieldDesc {
        path: "markdown.remote_images",
        page: Files,
        label: "Remote images",
        help: "Load remote `http(s)` images when they scroll near the viewport. When `false`, remote images render as links and no network requests are made.",
        kind: Bool,
    },
    FieldDesc {
        path: "markdown.mermaid",
        page: Files,
        label: "Mermaid diagrams",
        help: "Render `mermaid` fenced blocks as diagrams in pure Rust.",
        kind: Bool,
    },
    FieldDesc {
        path: "project.env_quotes",
        page: Files,
        label: "Quote new .env values",
        help: "Start with \"Wrap in quotes\" on when adding a value to a `.env`.",
        kind: Bool,
    },
    FieldDesc {
        path: "project.hide_env_values",
        page: Files,
        label: "Hide .env values",
        help: "Open `.env` files with their values hidden (`Ctrl+V` shows them).",
        kind: Bool,
    },
    FieldDesc {
        path: "project.alerts",
        page: Files,
        label: "Project alerts",
        help: "Check the project for exposed secrets and other problems.",
        kind: Bool,
    },
    FieldDesc {
        path: "code_editor.tab_size",
        page: Files,
        label: "Tab size",
        help: "Tab stop width in spaces (clamped to 1..=8).",
        kind: int(CODE_EDITOR_TAB_SIZE_RANGE, 1),
    },
    FieldDesc {
        path: "code_editor.insert_spaces",
        page: Files,
        label: "Insert spaces",
        help: "Insert spaces when pressing Tab; `false` inserts a literal tab character.",
        kind: Bool,
    },
    FieldDesc {
        path: "code_editor.auto_close_brackets",
        page: Files,
        label: "Auto-close brackets",
        help: "Automatically insert matching closing brackets and quotes while typing.",
        kind: Bool,
    },
    FieldDesc {
        path: "code_editor.auto_close_tags",
        page: Files,
        label: "Auto-close tags",
        help: "Add the closing tag while typing HTML, Astro, JSX and MDX.",
        kind: Bool,
    },
    FieldDesc {
        path: "code_editor.color_swatches",
        page: Files,
        label: "Color swatches",
        help: "Show a swatch before each color written in the code.",
        kind: Bool,
    },
    FieldDesc {
        path: "code_editor.auto_save",
        page: Files,
        label: "Auto-save",
        help: "Automatically save modified files after typing pauses.",
        kind: Bool,
    },
    FieldDesc {
        path: "code_editor.auto_save_delay_ms",
        page: Files,
        label: "Auto-save delay (ms)",
        help: "Milliseconds to wait after the last edit before auto-saving (clamped to 300..=10000).",
        kind: int(CODE_EDITOR_AUTO_SAVE_DELAY_RANGE, 100),
    },
    FieldDesc {
        path: "code_editor.trim_trailing_whitespace",
        page: Files,
        label: "Trim trailing whitespace",
        help: "Remove trailing spaces and tabs from every line when saving.",
        kind: Bool,
    },
    FieldDesc {
        path: "code_editor.confirm_trash",
        page: Files,
        label: "Confirm move to trash",
        help: "Ask for confirmation before moving files or folders to the system trash.",
        kind: Bool,
    },
    FieldDesc {
        path: "code_editor.local_validation",
        page: Files,
        label: "Local syntax validation",
        help: "Run in-process syntax validation (JSON/JSONC, TOML, YAML, unclosed brackets) while typing.",
        kind: Bool,
    },
    FieldDesc {
        path: "code_editor.inline_diagnostics",
        page: Files,
        label: "Problems next to the code",
        help: "Show the problem of each line after its text, and tint the line.",
        kind: Bool,
    },
    FieldDesc {
        path: "code_editor.lint_on_save",
        page: Files,
        label: "Lint on save",
        help: "Run the detected external CLI linter automatically when saving a file.",
        kind: Bool,
    },
    FieldDesc {
        path: "code_editor.format_on_save",
        page: Files,
        label: "Format on save",
        help: "Format the document automatically before writing it to disk on save.",
        kind: Bool,
    },
    FieldDesc {
        path: "code_editor.word_completions",
        page: Files,
        label: "Word completions",
        help: "Suggest identifiers from the current file while typing.",
        kind: Bool,
    },
    FieldDesc {
        path: "code_editor.snippets.enabled",
        page: Files,
        label: "Snippets",
        help: "Enable per-language code snippets in the completion popup.",
        kind: Bool,
    },
    FieldDesc {
        path: "code_editor.snippets.by_language",
        page: Files,
        label: "Custom snippets",
        help: "Custom or overridden snippets keyed by language ID (e.g. `\"html\"`, `\"typescript\"`, `\"*\"`).",
        kind: Composite,
    },
    // Language Servers (LSP, SPEC 26)
    FieldDesc {
        path: "code_editor.lsp.enabled",
        page: Files,
        label: "Language servers (LSP)",
        help: "Enable lazy Language Server Protocol integration in the code editor.",
        kind: Bool,
    },
    FieldDesc {
        path: "code_editor.lsp.idle_timeout_secs",
        page: Files,
        label: "LSP idle shutdown (s)",
        help: "Seconds to wait after closing the last file of a server before shutting it down.",
        kind: int(crate::config::LSP_IDLE_TIMEOUT_RANGE, 10),
    },
    FieldDesc {
        path: "code_editor.lsp.max_servers",
        page: Files,
        label: "Max active LSP servers",
        help: "Maximum number of concurrent LSP server processes (LRU eviction).",
        kind: int(crate::config::LSP_MAX_SERVERS_RANGE, 1),
    },
    FieldDesc {
        path: "code_editor.lsp.max_file_size_kb",
        page: Files,
        label: "LSP max file size (KiB)",
        help: "Maximum file size in KiB synced to an LSP server (larger files stay local-only).",
        kind: int(crate::config::LSP_MAX_FILE_SIZE_KB_RANGE, 128),
    },
    FieldDesc {
        path: "code_editor.lsp.hover",
        page: Files,
        label: "LSP hover tooltips",
        help: "Show hover type/documentation tooltips on pointer pause or Ctrl+K Ctrl+I.",
        kind: Bool,
    },
    FieldDesc {
        path: "code_editor.lsp.signature_help",
        page: Files,
        label: "LSP signature help",
        help: "Show function parameter hints while typing `(` or `,`.",
        kind: Bool,
    },
    FieldDesc {
        path: "code_editor.lsp.suppress_redundant_cli_linters",
        page: Files,
        label: "Suppress redundant CLI linters",
        help: "Skip redundant CLI type-checkers (`tsc`, `cargo check`) when the matching LSP is Ready.",
        kind: Bool,
    },
    FieldDesc {
        path: "code_editor.lsp.servers",
        page: Files,
        label: "Custom LSP servers",
        help: "Per-language overrides and custom LSP servers keyed by language/server ID.",
        kind: Composite,
    },
    FieldDesc {
        path: "code_editor.linters",
        page: Files,
        label: "Custom linters",
        help: "Custom CLI linter overrides keyed by file extension or language name.",
        kind: Composite,
    },
    FieldDesc {
        path: "code_editor.formatters",
        page: Files,
        label: "Custom formatters",
        help: "Custom stdin/stdout formatter overrides keyed by file extension or language name.",
        kind: Composite,
    },
    // Session (SPEC 14)
    FieldDesc {
        path: "session.restore",
        page: Session,
        label: "Restore last session",
        help: "Reopen the saved tabs, their folders and their output at startup. The session is saved either way.",
        kind: Bool,
    },
    FieldDesc {
        path: "session.max_lines_per_tab",
        page: Session,
        label: "Saved lines per tab",
        help: "Output lines saved per tab (clamped to 0..=50000); 0 saves the tabs and folders without their output.",
        kind: int(SESSION_MAX_LINES_RANGE, 1_000),
    },
    FieldDesc {
        path: "session.max_save_delay_secs",
        page: Session,
        label: "Max save delay (s)",
        help: "Longest wait, in seconds, before saving while output keeps coming (clamped to 2..=60).",
        kind: int(SESSION_MAX_SAVE_DELAY_RANGE, 1),
    },
    FieldDesc {
        path: "session.confirm_close",
        page: Session,
        label: "Confirm before closing",
        help: "Ask before closing: \"never\", \"running\" (only with running commands) or \"always\".",
        kind: Choice(&["never", "running", "always"]),
    },
    FieldDesc {
        path: "session.close_timeout_ms",
        page: Session,
        label: "Close timeout (ms)",
        help: "Milliseconds a running command gets after Ctrl+C before it is killed on close (clamped to 500..=10000).",
        kind: int(SESSION_CLOSE_TIMEOUT_RANGE, 100),
    },
    FieldDesc {
        path: "browser.detect_ports",
        page: Session,
        label: "Detect local servers",
        help: "Detect local server URLs (localhost, 127.0.0.1, 0.0.0.0, [::1]) in the output for the Browser button.",
        kind: Bool,
    },
    FieldDesc {
        path: "browser.embedded",
        page: Session,
        label: "Built-in browser",
        help: "Open pages in xlr8's browser panel (docked on the right or floating); off uses the system browser.",
        kind: Bool,
    },
    FieldDesc {
        path: "browser.open_on_detect",
        page: Session,
        label: "Open on new server",
        help: "Open the browser panel when a server of the active tab starts listening and the panel shows nothing.",
        kind: Bool,
    },
    FieldDesc {
        path: "browser.reload_on_restart",
        page: Session,
        label: "Reload on server restart",
        help: "Reload the page when its local server prints its URL again and listens (a restart).",
        kind: Bool,
    },
    FieldDesc {
        path: "browser.capture_console",
        page: Session,
        label: "Count console errors",
        help: "Count the page's console errors and warnings in the toolbar.",
        kind: Bool,
    },
    FieldDesc {
        path: "browser.search_url",
        page: Session,
        label: "Search URL",
        help: "Search URL for text that is not an address; `%s` is the query.",
        kind: Text,
    },
    FieldDesc {
        path: "notifications.enabled",
        page: Session,
        label: "Desktop notifications",
        help: "Notify about events of tabs that are not visible.",
        kind: Bool,
    },
    FieldDesc {
        path: "notifications.osc",
        page: Session,
        label: "Notifications from programs",
        help: "Accept notifications sent by programs (OSC 9 and OSC 777).",
        kind: Bool,
    },
    FieldDesc {
        path: "notifications.long_command_secs",
        page: Session,
        label: "Long command (s)",
        help: "Notify when a command that ran at least this many seconds finishes (clamped to 0..=3600); 0 turns it off.",
        kind: int(LONG_COMMAND_SECS_RANGE, 1),
    },
    FieldDesc {
        path: "updates.check",
        page: Session,
        label: "Check for updates",
        help: "Ask GitHub for a newer release a few seconds after starting and then every six hours.",
        kind: Bool,
    },
    // Source Control (SPEC 17)
    FieldDesc {
        path: "source_control.auto_fetch_minutes",
        page: SourceControl,
        label: "Automatic fetch (min)",
        help: "Minutes between automatic fetches while the window is focused (clamped to 0..=1440); 0 turns it off.",
        kind: int(AUTO_FETCH_MINUTES_RANGE, 5),
    },
    FieldDesc {
        path: "source_control.confirm_discard",
        page: SourceControl,
        label: "Confirm discards",
        help: "Ask before discarding changes.",
        kind: Bool,
    },
    FieldDesc {
        path: "source_control.smart_commit",
        page: SourceControl,
        label: "Commit with nothing staged",
        help: "Committing with nothing staged: \"ask\", \"always\" (stage everything and commit) or \"never\" (show an error).",
        kind: Choice(&["ask", "always", "never"]),
    },
    FieldDesc {
        path: "source_control.graph_page_size",
        page: SourceControl,
        label: "Graph page size",
        help: "Commits loaded per page in the Graph section (clamped to 50..=2000).",
        kind: int(GRAPH_PAGE_SIZE_RANGE, 50),
    },
    FieldDesc {
        path: "source_control.ai.model",
        page: SourceControl,
        label: "Model",
        help: "OpenRouter model id (`\"vendor/model\"`); empty disables the button.",
        kind: AiModel,
    },
    FieldDesc {
        path: "source_control.ai.max_diff_kb",
        page: SourceControl,
        label: "Largest diff sent (KB)",
        help: "Largest diff sent, in KB (clamped to 4..=512); a longer diff is cut and the full file list is added.",
        kind: int(AI_MAX_DIFF_KB_RANGE, 4),
    },
    FieldDesc {
        path: "source_control.ai.recent_commits",
        page: SourceControl,
        label: "Recent commits as style guide",
        help: "Recent commit subjects sent as a style guide (clamped to 0..=50).",
        kind: int(AI_RECENT_COMMITS_RANGE, 1),
    },
    FieldDesc {
        path: "source_control.ai.system_prompt",
        page: SourceControl,
        label: "System prompt",
        help: "System prompt; `null` uses the bundled one.",
        kind: OptText,
    },
    // API (SPEC 28)
    FieldDesc {
        path: "api.timeout_secs",
        page: Api,
        label: "Time limit (s)",
        help: "Seconds before a request is given up.",
        kind: int((1, 600), 5),
    },
    FieldDesc {
        path: "api.max_response_mb",
        page: Api,
        label: "Response limit (MB)",
        help: "Megabytes of a response body kept; more is truncated.",
        kind: int((1, 1024), 5),
    },
    FieldDesc {
        path: "api.follow_redirects",
        page: Api,
        label: "Follow redirects",
        help: "Follow redirects.",
        kind: Bool,
    },
    FieldDesc {
        path: "api.max_redirects",
        page: Api,
        label: "Max redirects",
        help: "Redirects followed at most.",
        kind: int((0, 50), 1),
    },
    FieldDesc {
        path: "api.history_per_endpoint",
        page: Api,
        label: "Responses kept per endpoint",
        help: "Responses kept per endpoint; 0 turns the history off.",
        kind: int((0, 200), 5),
    },
    FieldDesc {
        path: "api.use_system_certs",
        page: Api,
        label: "System certificates",
        help: "Trust the operating system's certificates too.",
        kind: Bool,
    },
    // SQL (SPEC 37)
    #[cfg(feature = "sql")]
    FieldDesc {
        path: "sql.max_rows",
        page: Sql,
        label: "Row limit",
        help: "Rows of a result kept in memory; export has no limit.",
        kind: int((100, 1_000_000), 1000),
    },
    #[cfg(feature = "sql")]
    FieldDesc {
        path: "sql.query_timeout_secs",
        page: Sql,
        label: "Query time limit (s)",
        help: "Seconds before a query is cancelled; 0: no limit.",
        kind: int((0, 86_400), 5),
    },
    #[cfg(feature = "sql")]
    FieldDesc {
        path: "sql.max_cell_chars",
        page: Sql,
        label: "Cell length",
        help: "Characters of a cell painted before it is cut.",
        kind: int((50, 100_000), 50),
    },
    #[cfg(feature = "sql")]
    FieldDesc {
        path: "sql.history_limit",
        page: Sql,
        label: "History per connection",
        help: "Queries kept per connection; 0 turns the history off.",
        kind: int((0, 100_000), 100),
    },
    // Remote (SPEC 29). `enabled` asks for confirmation: its own control.
    FieldDesc {
        path: "remote.enabled",
        page: Remote,
        label: "Remote",
        help: "Serve the terminals to approved devices.",
        kind: Composite,
    },
    FieldDesc {
        path: "remote.local_port",
        page: Remote,
        label: "Local port",
        help: "Port on 127.0.0.1. Never reachable from the network.",
        kind: int(REMOTE_LOCAL_PORT_RANGE, 1),
    },
    FieldDesc {
        path: "remote.https_port",
        page: Remote,
        label: "Tailnet HTTPS port",
        help: "Port of the Tailscale Serve route.",
        kind: int(REMOTE_HTTPS_PORT_RANGE, 1),
    },
    FieldDesc {
        path: "remote.share_ports",
        page: Remote,
        label: "Share local servers",
        help: "Let the phone publish a terminal's local server to the tailnet.",
        kind: Bool,
    },
    // Keybindings
    FieldDesc {
        path: "keybindings",
        page: Keybindings,
        label: "Keybindings",
        help: "Shortcut overrides: action → combination (`\"ctrl+shift+c\"`), `null` disables it. `windows`, `linux` and `macos` override the general map on their OS.",
        kind: Composite,
    },
    // History
    FieldDesc {
        path: "history.enabled",
        page: History,
        label: "Record history",
        help: "Record successful commands and usage statistics.",
        kind: Bool,
    },
    FieldDesc {
        path: "history.max_entries",
        page: History,
        label: "Max history entries",
        help: "Maximum stored history entries (clamped to 100..=100000).",
        kind: int(HISTORY_MAX_ENTRIES_RANGE, 100),
    },
    // Advanced
    FieldDesc {
        path: "version",
        page: Advanced,
        label: "Config version",
        help: "Format version of this file.",
        kind: ReadOnly,
    },
    // The Extensions view changes them (SPEC 42): no control here.
    FieldDesc {
        path: "extensions.api",
        page: Advanced,
        label: "API Client",
        help: "API client.",
        kind: Composite,
    },
    FieldDesc {
        path: "extensions.sql",
        page: Advanced,
        label: "SQL Client",
        help: "SQL client.",
        kind: Composite,
    },
    FieldDesc {
        path: "extensions.browser",
        page: Advanced,
        label: "Browser",
        help: "Built-in browser and Live Preview.",
        kind: Composite,
    },
    FieldDesc {
        path: "extensions.remote",
        page: Advanced,
        label: "Remote",
        help: "Terminals from the phone. Turning it on does not open the access: that is `remote.enabled`.",
        kind: Composite,
    },
    FieldDesc {
        path: "extensions.ssh",
        page: Advanced,
        label: "SSH",
        help: "SSH profiles, hosts and port forwarding.",
        kind: Composite,
    },
    FieldDesc {
        path: "extensions.language_servers",
        page: Advanced,
        label: "Language Servers",
        help: "Language servers of the code editor.",
        kind: Composite,
    },
    FieldDesc {
        path: "extensions.linters",
        page: Advanced,
        label: "Linters & Formatters",
        help: "Command-line linters and formatters.",
        kind: Composite,
    },
    FieldDesc {
        path: "extensions.ai_commit",
        page: Advanced,
        label: "AI Commit Messages",
        help: "AI commit messages.",
        kind: Composite,
    },
    FieldDesc {
        path: "extensions.utilities",
        page: Advanced,
        label: "Text Utilities",
        help: "Text utilities of the command palette.",
        kind: Composite,
    },
];

impl FieldDesc {
    /// Whether the field applies on this OS: `window.decorations` is
    /// ignored on macOS, so its row is hidden there.
    pub fn shown(&self, on: ExtensionSet) -> bool {
        let owners = extensions_of_field(self);
        if !owners.is_empty() && !owners.iter().any(|&id| on.contains(id)) {
            return false;
        }
        // The extensions have their own view (SPEC 42).
        !(cfg!(target_os = "macos") && self.path == "window.decorations")
            && !self.path.starts_with("extensions.")
    }
}

/// The extensions that use `field`: shown while any of them is on. Empty for
/// a field of the core.
pub fn extensions_of_field(field: &FieldDesc) -> &'static [ExtensionId] {
    const LINTERS: [&str; 4] = [
        "code_editor.lint_on_save",
        "code_editor.format_on_save",
        "code_editor.linters",
        "code_editor.formatters",
    ];
    match field.path {
        "browser.detect_ports" => &[ExtensionId::Browser, ExtensionId::Api],
        path if path.starts_with("browser.") => &[ExtensionId::Browser],
        path if path.starts_with("source_control.ai.") => &[ExtensionId::AiCommit],
        path if path.starts_with("code_editor.lsp.") => &[ExtensionId::LanguageServers],
        path if LINTERS.contains(&path) => &[ExtensionId::Linters],
        _ => match field.page.extension() {
            Some(ExtensionId::Ssh) => &[ExtensionId::Ssh],
            Some(ExtensionId::Api) => &[ExtensionId::Api],
            Some(ExtensionId::Sql) => &[ExtensionId::Sql],
            Some(ExtensionId::Remote) => &[ExtensionId::Remote],
            _ => &[],
        },
    }
}

/// Indices into [`FIELDS`] whose label, help or JSON key contains `query`,
/// case-insensitively. An empty (or blank) query matches nothing.
pub fn search(query: &str, on: ExtensionSet) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    FIELDS
        .iter()
        .enumerate()
        .filter(|(_, f)| f.shown(on))
        .filter(|(_, f)| {
            f.label.to_lowercase().contains(&query)
                || f.help.to_lowercase().contains(&query)
                || f.path.to_lowercase().contains(&query)
        })
        .map(|(i, _)| i)
        .collect()
}

/// Fields shown on `page`, in registry order.
pub fn fields_of(
    page: SettingsPage,
    on: ExtensionSet,
) -> impl Iterator<Item = (usize, &'static FieldDesc)> {
    FIELDS
        .iter()
        .enumerate()
        .filter(move |(_, f)| f.page == page && f.shown(on))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::schema::config_schema;
    use serde_json::{Map, Value};
    use std::collections::BTreeMap;

    #[test]
    fn hidden_when_off_settings_have_no_page_nor_field_of_it() {
        for &id in ExtensionId::ALL {
            let mut on = ExtensionSet::all();
            on.set(id, false);
            assert!(SettingsPage::shown(on).all(|p| p.extension() != Some(id)));
            for page in SettingsPage::ALL {
                for (_, field) in fields_of(page, on) {
                    let owners = extensions_of_field(field);
                    assert!(owners.is_empty() || owners.iter().any(|&o| on.contains(o)));
                }
            }
        }
        let none = ExtensionSet::default();
        assert!(search("openrouter", none).is_empty());
        assert!(search("browser.", none).is_empty());
        assert!(search("code_editor.lsp", none).is_empty());
        assert!(search("format on save", none).is_empty());
        // Finding ports serves the browser and the API client.
        for id in [ExtensionId::Browser, ExtensionId::Api] {
            let on: ExtensionSet = [id].into_iter().collect();
            assert_eq!(
                !search("browser.detect_ports", on).is_empty(),
                on.contains(id)
            );
        }
        // On again: where it was.
        let all: Vec<SettingsPage> = SettingsPage::shown(ExtensionSet::all()).collect();
        assert_eq!(all, SettingsPage::ALL);
    }

    /// Leaf keys of the schema with their description and enum, `profiles`
    /// and `keybindings` treated as leaves.
    fn schema_leaves() -> BTreeMap<String, (Option<String>, Option<Vec<String>>)> {
        let schema: Value = serde_json::from_str(&config_schema()).unwrap();
        let defs = schema["definitions"].as_object().unwrap().clone();
        let mut out = BTreeMap::new();
        walk(
            &defs,
            schema["properties"].as_object().unwrap(),
            "",
            &mut out,
        );
        out
    }

    fn resolve<'v>(defs: &'v Map<String, Value>, prop: &'v Value) -> &'v Value {
        if let Some(Value::String(r)) = prop.get("$ref") {
            return &defs[r.rsplit('/').next().unwrap()];
        }
        if let Some(Value::Array(all)) = prop.get("allOf") {
            return resolve(defs, &all[0]);
        }
        prop
    }

    fn walk(
        defs: &Map<String, Value>,
        props: &Map<String, Value>,
        prefix: &str,
        out: &mut BTreeMap<String, (Option<String>, Option<Vec<String>>)>,
    ) {
        for (key, prop) in props {
            if key == "$schema" {
                continue;
            }
            let path = format!("{prefix}{key}");
            let resolved = resolve(defs, prop);
            let composite = (prefix.is_empty() && (key == "profiles" || key == "keybindings"))
                || (prefix == "appearance." && (key == "dark" || key == "light"));
            match resolved.get("properties").and_then(Value::as_object) {
                Some(children) if !composite => walk(defs, children, &format!("{path}."), out),
                _ => {
                    let help = prop
                        .get("description")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    let variants = resolved.get("enum").and_then(Value::as_array).map(|v| {
                        v.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    });
                    out.insert(path, (help, variants));
                }
            }
        }
    }

    #[test]
    fn every_config_leaf_has_exactly_one_field() {
        let leaves = schema_leaves();
        for path in leaves.keys() {
            // Without the feature the `sql` keys are accepted and ignored.
            if !cfg!(feature = "sql") && path.starts_with("sql.") {
                continue;
            }
            let n = FIELDS.iter().filter(|f| f.path == path).count();
            assert_eq!(n, 1, "config key `{path}` needs exactly one FieldDesc");
        }
        for f in FIELDS {
            assert!(
                leaves.contains_key(f.path),
                "FieldDesc `{}` is not a config key",
                f.path
            );
        }
        for key in ["profiles", "keybindings"] {
            let f = FIELDS.iter().find(|f| f.path == key).unwrap();
            assert!(matches!(f.kind, FieldKind::Composite), "{key}");
        }
    }

    #[test]
    fn help_is_the_doc_comment_and_choices_match_the_schema() {
        let leaves = schema_leaves();
        for f in FIELDS {
            let (help, variants) = &leaves[f.path];
            assert_eq!(Some(f.help), help.as_deref(), "help of `{}`", f.path);
            if let FieldKind::Choice(options) = f.kind {
                let mut ours: Vec<_> = options.iter().map(|s| s.to_string()).collect();
                let mut theirs = variants.clone().unwrap_or_default();
                ours.sort();
                theirs.sort();
                assert_eq!(ours, theirs, "choices of `{}`", f.path);
            }
        }
    }

    #[test]
    fn numeric_ranges_are_sane() {
        for f in FIELDS {
            match f.kind {
                FieldKind::Int { min, max, step } => assert!(min < max && step > 0, "{}", f.path),
                FieldKind::Float { min, max, step, .. } => {
                    assert!(min < max && step > 0.0, "{}", f.path)
                }
                _ => {}
            }
        }
    }

    #[test]
    fn fields_are_grouped_by_page_in_order() {
        let order = |p: SettingsPage| SettingsPage::ALL.iter().position(|&q| q == p).unwrap();
        assert!(
            FIELDS
                .windows(2)
                .all(|w| order(w[0].page) <= order(w[1].page))
        );
        assert_eq!(fields_of(Layout, ExtensionSet::all()).count(), 7);
        assert!(fields_of(Themes, ExtensionSet::all()).next().is_none());
    }

    #[test]
    fn search_matches_label_help_and_key_case_insensitively() {
        let paths = |q: &str| -> Vec<&str> {
            search(q, ExtensionSet::all())
                .iter()
                .map(|&i| FIELDS[i].path)
                .collect()
        };
        let size = paths("size");
        assert!(size.contains(&"font.size"), "{size:?}");
        // "size" appears in help text too ("multiple of the font size").
        assert!(size.contains(&"font.line_height"), "{size:?}");
        assert!(!size.contains(&"cursor.blink"));
        assert_eq!(paths("SCROLLBACK"), ["scrollback_lines"]);
        // By JSON key only.
        assert_eq!(paths("max_height"), ["editor.max_height_lines"]);
        // By label only.
        assert!(paths("blinking").contains(&"cursor.blink"));
        assert_eq!(paths("box drawing"), ["font.builtin_box_drawing"]);
        assert!(paths("").is_empty());
        assert!(paths("   ").is_empty());
        assert!(paths("no such option").is_empty());
        assert_eq!(paths("smooth_cursor"), ["ui.smooth_cursor"]);
    }

    #[test]
    fn title_bar_row_is_hidden_only_on_macos() {
        let shown =
            fields_of(Appearance, ExtensionSet::all()).any(|(_, f)| f.path == "window.decorations");
        assert_eq!(shown, !cfg!(target_os = "macos"));
        assert_eq!(
            search("title bar", ExtensionSet::all()).is_empty(),
            cfg!(target_os = "macos")
        );
        assert!(fields_of(Appearance, ExtensionSet::all()).any(|(_, f)| f.path == "ui.animations"));
    }
}
