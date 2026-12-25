//! Embedded Lucide icon font subset (`assets/icons/lucide-subset.ttf`), drawn
//! with a thin stroke by `scripts/icons.py`.

/// Embedded TTF bytes of the subsetted Lucide icon font (ISC license, see
/// `assets/icons/LICENSE.md`).
pub const LUCIDE_TTF: &[u8] = include_bytes!("../../assets/icons/lucide-subset.ttf");

/// Font family name registered inside `lucide-subset.ttf`.
pub const ICON_FAMILY: &str = "lucide";

/// Icons available in the embedded Lucide subset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
// Some icons are reserved for SPEC 07/08/10/11.
pub enum Icon {
    Terminal,
    SquareTerminal,
    Folder,
    FolderOpen,
    Globe,
    Settings,
    GitBranch,
    ArrowUp,
    /// The API client (SPEC 28).
    Send,
    ArrowDown,
    Close,
    Info,
    Warning,
    AlertCircle,
    Error,
    Success,
    Plus,
    Search,
    PanelLeft,
    ChevronRight,
    ChevronDown,
    File,
    FileCode,
    Copy,
    Check,
    /// Statistics panel (SPEC 09).
    Chart,
    /// Settings screen (SPEC 10): reset `↺`, number steppers, transfer and
    /// theme card actions.
    RotateCcw,
    Minus,
    ChevronUp,
    Download,
    Upload,
    Trash,
    Pencil,
    /// File explorer, viewer and diff (SPEC 13).
    FileText,
    FileJson,
    FileImage,
    FileArchive,
    FileLock,
    FileCog,
    GitCompare,
    ListTree,
    ExternalLink,
    FolderSearch,
    Eye,
    /// Sessions, notifications (SPEC 14).
    Bell,
    History,
    /// Embedded browser and floating panels (SPEC 14).
    ArrowLeft,
    ArrowRight,
    RotateCw,
    Smartphone,
    Tablet,
    Monitor,
    Bug,
    PanelRight,
    PictureInPicture,
    House,
    /// App resource usage in the status bar (CPU, GPU, RAM).
    Cpu,
    Gpu,
    MemoryStick,
    /// Maximize and restore a window.
    Maximize,
    Restore,
    /// Files: new file, new folder, collapse and refresh.
    FilePlus,
    FolderPlus,
    CollapseAll,
    Refresh,
    /// Hide the values of a `.env`.
    EyeOff,
    /// Tabs of the tools panel.
    Files,
    FolderCog,
    /// New group.
    LayersPlus,
    /// The Extensions view (SPEC 42).
    Blocks,
    /// Merge and split the side panels.
    Merge,
    Split,
    /// Discard changes.
    Undo,
    /// Stop a task.
    Stop,
    /// More actions.
    Ellipsis,
    /// Stats.
    BarChart,
    /// SSH hosts (SPEC 36).
    Server,
    /// Close the browser's page.
    Power,
    /// The SQL panel and its tree (SPEC 39).
    #[cfg_attr(not(feature = "sql"), allow(dead_code))]
    Database,
    #[cfg_attr(not(feature = "sql"), allow(dead_code))]
    Schema,
    #[cfg_attr(not(feature = "sql"), allow(dead_code))]
    Table,
    #[cfg_attr(not(feature = "sql"), allow(dead_code))]
    Columns,
    #[cfg_attr(not(feature = "sql"), allow(dead_code))]
    Key,
}

impl Icon {
    /// Unicode PUA codepoint of this icon in `lucide-subset.ttf`, with its
    /// Lucide name: `scripts/icons.py` builds the font from this list.
    // Used by UI widgets in Steps 5–7.
    pub const fn codepoint(self) -> char {
        match self {
            Self::Terminal => '\u{E181}',         // terminal
            Self::Server => '\u{E153}',           // server
            Self::SquareTerminal => '\u{E20A}',   // square-terminal
            Self::Folder => '\u{E0D7}',           // folder
            Self::FolderOpen => '\u{E247}',       // folder-open
            Self::Globe => '\u{E0E8}',            // globe
            Self::Settings => '\u{E154}',         // settings
            Self::GitBranch => '\u{E0E2}',        // git-branch
            Self::ArrowUp => '\u{E04A}',          // arrow-up
            Self::Send => '\u{E152}',             // send
            Self::ArrowDown => '\u{E042}',        // arrow-down
            Self::Close => '\u{E1B2}',            // x
            Self::Info => '\u{E0F9}',             // info
            Self::Warning => '\u{E193}',          // triangle-alert
            Self::AlertCircle => '\u{E077}',      // circle-alert
            Self::Error => '\u{E084}',            // circle-x
            Self::Success => '\u{E226}',          // circle-check
            Self::Plus => '\u{E13D}',             // plus
            Self::Search => '\u{E151}',           // search
            Self::PanelLeft => '\u{E12A}',        // panel-left
            Self::ChevronRight => '\u{E06F}',     // chevron-right
            Self::ChevronDown => '\u{E06D}',      // chevron-down
            Self::File => '\u{E0C0}',             // file
            Self::FileCode => '\u{E0C3}',         // file-code
            Self::Copy => '\u{E09E}',             // copy
            Self::Check => '\u{E06C}',            // check
            Self::Chart => '\u{E2A3}',            // chart-column
            Self::RotateCcw => '\u{E148}',        // rotate-ccw
            Self::Minus => '\u{E11C}',            // minus
            Self::ChevronUp => '\u{E070}',        // chevron-up
            Self::Download => '\u{E0B2}',         // download
            Self::Upload => '\u{E19E}',           // upload
            Self::Trash => '\u{E18E}',            // trash-2
            Self::Pencil => '\u{E1F9}',           // pencil
            Self::FileText => '\u{E0CC}',         // file-text
            Self::FileJson => '\u{E36B}',         // file-braces
            Self::FileImage => '\u{E31C}',        // file-image
            Self::FileArchive => '\u{E30D}',      // file-archive
            Self::FileLock => '\u{E31E}',         // file-lock
            Self::FileCog => '\u{E316}',          // file-cog
            Self::GitCompare => '\u{E359}',       // git-compare
            Self::ListTree => '\u{E408}',         // list-tree
            Self::ExternalLink => '\u{E0B9}',     // external-link
            Self::FolderSearch => '\u{E339}',     // folder-search
            Self::Eye => '\u{E0BA}',              // eye
            Self::Bell => '\u{E059}',             // bell
            Self::History => '\u{E1F5}',          // history
            Self::ArrowLeft => '\u{E048}',        // arrow-left
            Self::ArrowRight => '\u{E049}',       // arrow-right
            Self::RotateCw => '\u{E149}',         // rotate-cw
            Self::Smartphone => '\u{E163}',       // smartphone
            Self::Tablet => '\u{E17E}',           // tablet
            Self::Monitor => '\u{E11D}',          // monitor
            Self::Bug => '\u{E20C}',              // bug
            Self::PanelRight => '\u{E431}',       // panel-right
            Self::PictureInPicture => '\u{E3AF}', // picture-in-picture-2
            Self::House => '\u{E0F5}',            // house
            Self::Cpu => '\u{E0A9}',              // cpu
            Self::Gpu => '\u{E66A}',              // gpu
            Self::MemoryStick => '\u{E445}',      // memory-stick
            Self::Maximize => '\u{E113}',         // maximize-2
            Self::Restore => '\u{E11B}',          // minimize-2
            Self::FilePlus => '\u{E0C9}',         // file-plus
            Self::FolderPlus => '\u{E0D9}',       // folder-plus
            Self::CollapseAll => '\u{E3FC}',      // copy-minus
            Self::Refresh => '\u{E145}',          // refresh-cw
            Self::EyeOff => '\u{E0BB}',           // eye-off
            Self::Files => '\u{E0CF}',            // files
            Self::FolderCog => '\u{E331}',        // folder-cog
            Self::LayersPlus => '\u{E6E6}',       // layers-plus
            Self::Blocks => '\u{E4FA}',           // blocks
            Self::Merge => '\u{E44C}',            // combine
            Self::Split => '\u{E098}',            // columns-2
            Self::Undo => '\u{E2A1}',             // undo-2
            Self::Stop => '\u{E167}',             // square
            Self::Ellipsis => '\u{E0B6}',         // ellipsis
            Self::BarChart => '\u{E068}',         // chart-no-axes-column
            Self::Power => '\u{E140}',            // power
            Self::Database => '\u{E0AD}',         // database
            Self::Schema => '\u{E529}',           // layers
            Self::Table => '\u{E17D}',            // table
            Self::Columns => '\u{E099}',          // columns-3
            Self::Key => '\u{E4A3}',              // key-round
        }
    }

    /// Icon names offered for a profile (`profiles[].icon`), each accepted
    /// by [`Icon::from_name`].
    pub const PROFILE_NAMES: &[&str] = &[
        "terminal",
        "square-terminal",
        "folder",
        "globe",
        "git-branch",
        "file-code",
        "server",
        "settings",
        "chart",
        "search",
        "info",
    ];

    /// Maps a user-configured icon name (e.g. `profile.icon` in `config.json`)
    /// to a known Lucide icon.
    // Used by status bar in Step 7.
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "terminal" | "shell" => Some(Self::Terminal),
            "square-terminal" | "pwsh" | "powershell" | "cmd" => Some(Self::SquareTerminal),
            "folder" => Some(Self::Folder),
            "folder-open" => Some(Self::FolderOpen),
            "globe" | "browser" => Some(Self::Globe),
            "server" | "ssh" => Some(Self::Server),
            "settings" => Some(Self::Settings),
            "git-branch" | "git" => Some(Self::GitBranch),
            "arrow-up" => Some(Self::ArrowUp),
            "send" => Some(Self::Send),
            "arrow-down" => Some(Self::ArrowDown),
            "x" | "close" => Some(Self::Close),
            "info" => Some(Self::Info),
            "warning" | "triangle-alert" => Some(Self::Warning),
            "alert-circle" | "circle-alert" => Some(Self::AlertCircle),
            "error" | "circle-x" => Some(Self::Error),
            "success" | "circle-check" => Some(Self::Success),
            "plus" => Some(Self::Plus),
            "search" => Some(Self::Search),
            "panel-left" | "sidebar" => Some(Self::PanelLeft),
            "chevron-right" => Some(Self::ChevronRight),
            "chevron-down" => Some(Self::ChevronDown),
            "file" => Some(Self::File),
            "file-code" | "code" => Some(Self::FileCode),
            "copy" => Some(Self::Copy),
            "check" => Some(Self::Check),
            "chart" | "chart-column" => Some(Self::Chart),
            "rotate-ccw" | "reset" => Some(Self::RotateCcw),
            "minus" => Some(Self::Minus),
            "chevron-up" => Some(Self::ChevronUp),
            "download" => Some(Self::Download),
            "upload" => Some(Self::Upload),
            "trash" | "trash-2" => Some(Self::Trash),
            "pencil" | "edit" => Some(Self::Pencil),
            "file-text" => Some(Self::FileText),
            "file-json" => Some(Self::FileJson),
            "file-image" => Some(Self::FileImage),
            "file-archive" => Some(Self::FileArchive),
            "file-lock" => Some(Self::FileLock),
            "file-cog" => Some(Self::FileCog),
            "git-compare" => Some(Self::GitCompare),
            "list-tree" => Some(Self::ListTree),
            "external-link" => Some(Self::ExternalLink),
            "folder-search" => Some(Self::FolderSearch),
            "eye" => Some(Self::Eye),
            "bell" => Some(Self::Bell),
            "history" => Some(Self::History),
            "arrow-left" => Some(Self::ArrowLeft),
            "arrow-right" => Some(Self::ArrowRight),
            "rotate-cw" | "reload" => Some(Self::RotateCw),
            "smartphone" => Some(Self::Smartphone),
            "tablet" => Some(Self::Tablet),
            "monitor" => Some(Self::Monitor),
            "bug" => Some(Self::Bug),
            "panel-right" => Some(Self::PanelRight),
            "picture-in-picture" | "picture-in-picture-2" => Some(Self::PictureInPicture),
            "house" | "home" => Some(Self::House),
            "cpu" => Some(Self::Cpu),
            "gpu" => Some(Self::Gpu),
            "memory-stick" | "ram" => Some(Self::MemoryStick),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_font_is_valid_truetype() {
        // TrueType sfnt header starts with 0x00010000 ("true" or 0x00010000).
        assert!(LUCIDE_TTF.len() > 1000);
        assert_eq!(&LUCIDE_TTF[..4], &[0x00, 0x01, 0x00, 0x00]);
    }

    #[test]
    fn profile_icon_names_resolve() {
        for name in Icon::PROFILE_NAMES {
            assert!(Icon::from_name(name).is_some(), "{name}");
        }
    }

    #[test]
    fn icon_names_resolve_case_insensitively() {
        assert_eq!(Icon::from_name("Terminal"), Some(Icon::Terminal));
        assert_eq!(Icon::from_name("git-branch"), Some(Icon::GitBranch));
        assert_eq!(Icon::from_name("unknown-icon"), None);
    }
}
