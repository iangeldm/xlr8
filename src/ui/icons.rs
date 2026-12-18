//! Embedded Lucide icon font subset (`assets/icons/lucide-subset.ttf`).

/// Embedded TTF bytes of the subsetted Lucide icon font (ISC license, see
/// `assets/icons/LICENSE.md`).
pub const LUCIDE_TTF: &[u8] = include_bytes!("../../assets/icons/lucide-subset.ttf");

/// Font family name registered inside `lucide-subset.ttf`.
pub const ICON_FAMILY: &str = "lucide";

/// Icons available in the embedded Lucide subset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(dead_code)] // Some icons are reserved for SPEC 07/08/10/11.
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
}

impl Icon {
    /// Unicode PUA codepoint of this icon in `lucide-subset.ttf`.
    #[allow(dead_code)] // Used by UI widgets in Steps 5–7.
    pub const fn codepoint(self) -> char {
        match self {
            Self::Terminal => '\u{E181}',
            Self::SquareTerminal => '\u{E20A}',
            Self::Folder => '\u{E0D7}',
            Self::FolderOpen => '\u{E247}',
            Self::Globe => '\u{E0E8}',
            Self::Settings => '\u{E154}',
            Self::GitBranch => '\u{E0E2}',
            Self::ArrowUp => '\u{E04A}',
            Self::Send => '\u{E152}',
            Self::ArrowDown => '\u{E042}',
            Self::Close => '\u{E1B2}',
            Self::Info => '\u{E0F9}',
            Self::Warning => '\u{E193}',
            Self::AlertCircle => '\u{E077}',
            Self::Error => '\u{E084}',
            Self::Success => '\u{E226}',
            Self::Plus => '\u{E13D}',
            Self::Search => '\u{E151}',
            Self::PanelLeft => '\u{E12A}',
            Self::ChevronRight => '\u{E06F}',
            Self::ChevronDown => '\u{E06D}',
            Self::File => '\u{E0C0}',
            Self::FileCode => '\u{E0C3}',
            Self::Copy => '\u{E09E}',
            Self::Check => '\u{E06C}',
            Self::Chart => '\u{E2A3}',
            Self::RotateCcw => '\u{E148}',
            Self::Minus => '\u{E11C}',
            Self::ChevronUp => '\u{E070}',
            Self::Download => '\u{E0B2}',
            Self::Upload => '\u{E19E}',
            Self::Trash => '\u{E18E}',
            Self::Pencil => '\u{E1F9}',
            Self::FileText => '\u{E0CC}',
            Self::FileJson => '\u{E36B}',
            Self::FileImage => '\u{E31C}',
            Self::FileArchive => '\u{E30D}',
            Self::FileLock => '\u{E31E}',
            Self::FileCog => '\u{E316}',
            Self::GitCompare => '\u{E359}',
            Self::ListTree => '\u{E408}',
            Self::ExternalLink => '\u{E0B9}',
            Self::FolderSearch => '\u{E339}',
            Self::Eye => '\u{E0BA}',
            Self::Bell => '\u{E059}',
            Self::History => '\u{E1F5}',
            Self::ArrowLeft => '\u{E048}',
            Self::ArrowRight => '\u{E049}',
            Self::RotateCw => '\u{E149}',
            Self::Smartphone => '\u{E163}',
            Self::Tablet => '\u{E17E}',
            Self::Monitor => '\u{E11D}',
            Self::Bug => '\u{E20C}',
            Self::PanelRight => '\u{E431}',
            Self::PictureInPicture => '\u{E3AF}',
            Self::House => '\u{E0F5}',
            Self::Cpu => '\u{E0A9}',
            Self::Gpu => '\u{E66A}',
            Self::MemoryStick => '\u{E445}',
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
        "settings",
        "chart",
        "search",
        "info",
    ];

    /// Maps a user-configured icon name (e.g. `profile.icon` in `config.json`)
    /// to a known Lucide icon.
    #[allow(dead_code)] // Used by status bar in Step 7.
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "terminal" | "shell" => Some(Self::Terminal),
            "square-terminal" | "pwsh" | "powershell" | "cmd" => Some(Self::SquareTerminal),
            "folder" => Some(Self::Folder),
            "folder-open" => Some(Self::FolderOpen),
            "globe" | "browser" => Some(Self::Globe),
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
