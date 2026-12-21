//! `session.json` (SPEC 14): the saved window, layout, tabs and blocks.
//!
//! The output of each tab lives next to it in `session/<key>.ansi`; this
//! file only says how many lines it has and where each block is. Every
//! field added later carries `#[serde(default)]` and unknown keys are
//! ignored, so an older xlr8 reads a newer file of the same version.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::browser::Device;
use crate::files::diff::DiffMode;
use crate::shell::record::CommandState;
use crate::ui::float::{FloatRect, PanelMode};
use crate::ui::sidebar::SidebarSection;

/// Format version of `session.json`. A file with a larger one is left alone
/// and xlr8 starts clean.
pub const SESSION_VERSION: u32 = 1;

/// Where the last invalid `session.json` is moved (replacing the previous
/// copy).
pub const CORRUPT_FILE_NAME: &str = "session.corrupt.json";

/// Length of a tab key: 16 lowercase hex digits.
pub const TAB_KEY_LEN: usize = 16;

/// Most roots with expanded folders saved.
pub const MAX_EXPANDED_ROOTS: usize = 50;
/// Most expanded folders saved per root.
pub const MAX_EXPANDED_PER_ROOT: usize = 500;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionFile {
    pub version: u32,
    pub saved_at: SystemTime,
    /// `false` while xlr8 runs; `true` only in the final save of an orderly
    /// close. Decides the label of the blocks that were running.
    #[serde(default)]
    pub clean_shutdown: bool,
    #[serde(default)]
    pub window: WindowSnapshot,
    #[serde(default)]
    pub layout: LayoutSnapshot,
    /// Index in `tabs`.
    #[serde(default)]
    pub active_tab: usize,
    /// In visual order.
    #[serde(default)]
    pub tabs: Vec<TabSnapshot>,
    /// The query windows of the SQL client (SPEC 37). Kept apart from
    /// `tabs` so an older xlr8, which ignores unknown fields, still reads the
    /// rest; kept without the feature too, so the format is one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sql_windows: Vec<SqlWindowSnapshot>,
}

/// One query window: its connection and its text, never its results.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SqlWindowSnapshot {
    /// Name of its group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Saved connection id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// Temporary SQLite file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    /// At most 256 KB.
    #[serde(default)]
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowSnapshot {
    /// `MonitorHandle::name()`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monitor: Option<String>,
    /// `outer_position`, physical pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<(i32, i32)>,
    /// `inner_size`, physical pixels.
    pub size: (u32, u32),
    /// To convert the size when the monitor's scale changed.
    pub scale_factor: f64,
    pub maximized: bool,
    pub fullscreen: bool,
}

impl Default for WindowSnapshot {
    fn default() -> Self {
        Self {
            monitor: None,
            position: None,
            size: (0, 0),
            scale_factor: 1.0,
            maximized: false,
            fullscreen: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutSnapshot {
    pub sidebar_open: bool,
    /// Logical pixels.
    pub sidebar_width: f32,
    pub sidebar_section: SidebarSection,
    /// Folded sections of the Project tab (SPEC 32).
    pub project_folded: u8,
    /// The side panels (v0.16.0); older files have only the `sidebar_*`
    /// fields above, which still describe the Sessions panel.
    pub dock: Option<crate::ui::dock::DockLayout>,
    /// At most [`MAX_EXPANDED_ROOTS`] roots, [`MAX_EXPANDED_PER_ROOT`]
    /// folders each.
    pub expanded: Vec<ExpandedDirs>,
    /// Files and Changes in the sidebar or floating (SPEC 14).
    pub explorer_mode: PanelMode,
    /// The floating explorer (logical pixels) and whether it showed.
    pub explorer_float: Option<FloatRect>,
    pub explorer_float_open: bool,
    /// The built-in browser panel.
    pub browser: BrowserSnapshot,
    /// How each group's windows are arranged (SPEC 35); a group tiled
    /// automatically with equal sizes is not written. A group whose entry is
    /// not valid is left out when the file is read, and tiles automatically.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "lenient_mosaic"
    )]
    pub mosaic: Vec<GroupLayoutSnapshot>,
}

/// The layout of one group (SPEC 35).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GroupLayoutSnapshot {
    /// The group's name, as in `TabSnapshot::group`.
    pub group: String,
    pub layout: LayoutKindSnapshot,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum LayoutKindSnapshot {
    Auto { cols: Vec<f32>, rows: Vec<Vec<f32>> },
    Manual { root: SplitSnapshot },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SplitSnapshot {
    /// `TabSnapshot::key`.
    Pane { pane: String },
    Split {
        axis: crate::ui::split::SplitAxis,
        /// Share of `first`, 0.05 to 0.95.
        ratio: f32,
        first: Box<SplitSnapshot>,
        second: Box<SplitSnapshot>,
    },
}

/// Reads the entries one by one, so a damaged one does not cost the file.
fn lenient_mosaic<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<GroupLayoutSnapshot>, D::Error> {
    let entries = Vec::<Value>::deserialize(deserializer).unwrap_or_default();
    Ok(entries
        .into_iter()
        .filter_map(|entry| serde_json::from_value(entry).ok())
        .collect())
}

impl Default for LayoutSnapshot {
    fn default() -> Self {
        Self {
            sidebar_open: true,
            sidebar_width: 240.0,
            sidebar_section: SidebarSection::default(),
            project_folded: 0,
            dock: None,
            expanded: Vec::new(),
            explorer_mode: PanelMode::Docked,
            explorer_float: None,
            explorer_float_open: false,
            browser: BrowserSnapshot::default(),
            mosaic: Vec::new(),
        }
    }
}

/// The built-in browser panel in `session.json` (SPEC 14): where it was and
/// the page it showed (reloaded on restore; local servers usually restart
/// with the shells).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrowserSnapshot {
    pub open: bool,
    pub mode: PanelMode,
    /// Logical pixels.
    pub dock_width: f32,
    pub float_rect: Option<FloatRect>,
    /// Empty: the start page.
    pub url: String,
    pub device: Device,
    pub zoom: f64,
}

impl Default for BrowserSnapshot {
    fn default() -> Self {
        Self {
            open: false,
            mode: PanelMode::Docked,
            dock_width: crate::browser::DEFAULT_DOCK_WIDTH,
            float_rect: None,
            url: String::new(),
            device: Device::Responsive,
            zoom: 1.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpandedDirs {
    pub root: PathBuf,
    /// Relative to `root`, `/` as the separator.
    #[serde(default)]
    pub dirs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabSnapshot {
    /// 16 hex digits; the name of the `.ansi` file.
    pub key: String,
    /// Profile id.
    pub profile: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub osc_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<ViewSnapshot>,
    /// Only for SSH tabs (SPEC 36): the last cwd on the host, empty if it
    /// reported none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_cwd: Option<String>,
    /// Logical lines of the `.ansi` file (0 = no output).
    #[serde(default)]
    pub output_lines: u32,
    #[serde(default)]
    pub blocks: Vec<BlockSnapshot>,
    /// The group (session) it belongs to, by name (v0.17.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

impl TabSnapshot {
    /// `dir/<key>.ansi`, or `None` when the key is not 16 hex digits (a
    /// hand-edited file must not point outside `dir`).
    pub fn ansi_file(&self, dir: &Path) -> Option<PathBuf> {
        is_valid_key(&self.key).then(|| dir.join(format!("{}.ansi", self.key)))
    }
}

/// One open tab inside an editor window snapshot (SPEC 18).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditorTabSnapshot {
    pub path: PathBuf,
    #[serde(default)]
    pub top_line: u32,
}

/// The file(s) or diff a tab had open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ViewSnapshot {
    File {
        path: PathBuf,
        #[serde(default)]
        top_line: u32,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tabs: Vec<EditorTabSnapshot>,
        #[serde(default)]
        active_tab: usize,
    },
    Diff {
        path: PathBuf,
        #[serde(default)]
        mode: DiffMode,
        #[serde(default)]
        top_row: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockSnapshot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
    pub started_at: SystemTime,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<SystemTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub state: CommandState,
    /// Stopped with Ctrl+C by the safe close (it ended `interrupted`):
    /// restored with the «interrupted when xlr8 closed» label.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub interrupted_on_close: bool,
    /// Logical lines relative to the start of the `.ansi` file.
    pub prompt_line: u32,
    pub output_start: u32,
    pub end_line: u32,
}

/// A new random tab key: 16 lowercase hex digits.
pub fn new_key() -> String {
    let mut key = crate::shell::integration::new_nonce();
    key.truncate(TAB_KEY_LEN);
    key
}

/// `true` for 16 lowercase or uppercase hex digits.
pub fn is_valid_key(key: &str) -> bool {
    key.len() == TAB_KEY_LEN && key.bytes().all(|b| b.is_ascii_hexdigit())
}

/// What reading `session.json` found.
#[derive(Debug)]
pub enum LoadOutcome {
    /// No file: first start, or the session was cleared.
    Missing,
    Loaded(Box<SessionFile>),
    /// Unreadable or invalid. It was moved to `session.corrupt.json` (when
    /// `moved`); xlr8 starts clean and shows a warning toast.
    Corrupt {
        reason: String,
        moved: bool,
    },
    /// Written by a newer xlr8: left untouched, xlr8 starts clean (log only).
    NewerVersion(u32),
    /// Could not be read for another reason (permissions…): left untouched,
    /// xlr8 starts clean (log only).
    Unreadable(String),
}

/// Reads `path` (`data_dir/session.json`). Runs on the UI thread at
/// startup: the file holds only metadata, so it is small.
pub fn load(path: &Path) -> LoadOutcome {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return LoadOutcome::Missing,
        Err(err) if err.kind() == std::io::ErrorKind::InvalidData => {
            return quarantine(path, format!("not UTF-8 ({err})"));
        }
        Err(err) => return LoadOutcome::Unreadable(err.to_string()),
    };
    match parse(&text) {
        Ok(file) => LoadOutcome::Loaded(Box::new(file)),
        Err(ParseError::Newer(version)) => LoadOutcome::NewerVersion(version),
        Err(ParseError::Invalid(reason)) => quarantine(path, reason),
    }
}

/// Reads `session.json` at startup: the session to restore (if any) and the
/// warning toast to show (an invalid file was set aside).
pub fn read_for_startup(path: &Path) -> (Option<Box<SessionFile>>, Option<String>) {
    match load(path) {
        LoadOutcome::Missing => (None, None),
        LoadOutcome::Loaded(file) => (Some(file), None),
        LoadOutcome::Corrupt { reason, moved } => {
            let notice = if moved {
                format!(
                    "The saved session could not be read ({reason}). It was renamed to {CORRUPT_FILE_NAME} and xlr8 started clean."
                )
            } else {
                format!("The saved session could not be read ({reason}); xlr8 started clean.")
            };
            (None, Some(notice))
        }
        LoadOutcome::NewerVersion(version) => {
            log::info!(
                "session: {} was written by a newer xlr8 (version {version}); starting clean",
                path.display()
            );
            (None, None)
        }
        LoadOutcome::Unreadable(err) => {
            log::warn!(
                "session: cannot read {}: {err}; starting clean",
                path.display()
            );
            (None, None)
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ParseError {
    Newer(u32),
    Invalid(String),
}

/// Parses the text of `session.json`, checking its version first so a newer
/// file is never reported as invalid.
pub fn parse(text: &str) -> Result<SessionFile, ParseError> {
    let value: Value =
        serde_json::from_str(text).map_err(|err| ParseError::Invalid(err.to_string()))?;
    let version = value
        .get("version")
        .and_then(Value::as_u64)
        .ok_or_else(|| ParseError::Invalid("missing or invalid \"version\"".to_owned()))?;
    let version = u32::try_from(version).unwrap_or(u32::MAX);
    if version > SESSION_VERSION {
        return Err(ParseError::Newer(version));
    }
    if version == 0 {
        return Err(ParseError::Invalid("version 0".to_owned()));
    }
    serde_json::from_value(value).map_err(|err| ParseError::Invalid(err.to_string()))
}

/// Serializes `file` for writing (compact: the file is read by xlr8 only).
pub fn to_json(file: &SessionFile) -> String {
    // A struct of plain data with string keys cannot fail to serialize.
    serde_json::to_string(file).unwrap_or_default()
}

/// Moves the invalid `path` to `session.corrupt.json` next to it, replacing
/// the previous copy.
fn quarantine(path: &Path, reason: String) -> LoadOutcome {
    let target = path.with_file_name(CORRUPT_FILE_NAME);
    match std::fs::rename(path, &target) {
        Ok(()) => {
            log::warn!(
                "session: {}: {reason}; moved to {}",
                path.display(),
                target.display()
            );
            LoadOutcome::Corrupt {
                reason,
                moved: true,
            }
        }
        Err(err) => {
            log::warn!(
                "session: {}: {reason}; cannot move it: {err}",
                path.display()
            );
            LoadOutcome::Corrupt {
                reason,
                moved: false,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tab saved by v1.11.0 has no `remote_cwd`; a local one writes none.
    #[test]
    fn remote_cwd_is_optional() {
        let old: TabSnapshot =
            serde_json::from_str(r#"{"key": "00000000000000ff", "profile": "bash"}"#)
                .expect("an old tab");
        assert_eq!(old.remote_cwd, None);
        let text = serde_json::to_string(&old).expect("json");
        assert!(!text.contains("remote_cwd"), "{text}");
    }
    use crate::persist::temp_dir;
    use std::time::Duration;

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
    }

    fn sample() -> SessionFile {
        SessionFile {
            sql_windows: Vec::new(),
            version: SESSION_VERSION,
            saved_at: at(1_796_457_600),
            clean_shutdown: true,
            window: WindowSnapshot {
                monitor: Some(r"\\.\DISPLAY1".to_owned()),
                position: Some((120, -80)),
                size: (1600, 1000),
                scale_factor: 1.5,
                maximized: false,
                fullscreen: true,
            },
            layout: LayoutSnapshot {
                sidebar_open: true,
                sidebar_width: 260.0,
                sidebar_section: SidebarSection::Files,
                project_folded: 0,
                dock: None,
                expanded: vec![ExpandedDirs {
                    root: PathBuf::from("C:/dev/app"),
                    dirs: vec!["src".to_owned(), "src/ui".to_owned()],
                }],
                explorer_mode: PanelMode::Floating,
                explorer_float: Some(FloatRect {
                    x: 20.0,
                    y: 60.0,
                    w: 340.0,
                    h: 500.0,
                }),
                explorer_float_open: true,
                browser: BrowserSnapshot {
                    open: true,
                    mode: PanelMode::Docked,
                    dock_width: 600.0,
                    float_rect: None,
                    url: "http://localhost:5173/".to_owned(),
                    device: Device::Mobile,
                    zoom: 1.25,
                },
                mosaic: vec![GroupLayoutSnapshot {
                    group: "Group A".to_owned(),
                    layout: LayoutKindSnapshot::Auto {
                        cols: vec![1.0, 1.5],
                        rows: vec![vec![1.0], vec![1.0, 2.0]],
                    },
                }],
            },
            active_tab: 1,
            tabs: vec![
                TabSnapshot {
                    key: "3f9a0c1e7b2d4a55".to_owned(),
                    profile: "pwsh".to_owned(),
                    custom_title: Some("server".to_owned()),
                    osc_title: None,
                    cwd: Some(PathBuf::from("C:/dev/app")),
                    view: Some(ViewSnapshot::Diff {
                        path: PathBuf::from("C:/dev/app/src/main.rs"),
                        mode: DiffMode::Staged,
                        top_row: 12,
                    }),
                    remote_cwd: None,
                    output_lines: 812,
                    group: None,
                    blocks: vec![BlockSnapshot {
                        command: Some("npm run dev".to_owned()),
                        cwd: Some(PathBuf::from("C:/dev/app")),
                        started_at: at(1_796_457_000),
                        finished_at: None,
                        duration_ms: None,
                        exit_code: None,
                        state: CommandState::Running,
                        interrupted_on_close: false,
                        prompt_line: 790,
                        output_start: 791,
                        end_line: 811,
                    }],
                },
                TabSnapshot {
                    key: "00000000000000ff".to_owned(),
                    profile: "bash".to_owned(),
                    custom_title: None,
                    osc_title: Some("vim".to_owned()),
                    cwd: None,
                    view: Some(ViewSnapshot::File {
                        path: PathBuf::from("/home/me/notes.md"),
                        top_line: 40,
                        tabs: Vec::new(),
                        active_tab: 0,
                    }),
                    remote_cwd: None,
                    output_lines: 0,
                    group: None,
                    blocks: vec![BlockSnapshot {
                        command: None,
                        cwd: None,
                        started_at: at(10),
                        finished_at: Some(at(12)),
                        duration_ms: Some(2_000),
                        exit_code: Some(130),
                        state: CommandState::Interrupted,
                        interrupted_on_close: true,
                        prompt_line: 0,
                        output_start: 1,
                        end_line: 3,
                    }],
                },
            ],
        }
    }

    #[test]
    fn round_trip() {
        let file = sample();
        assert_eq!(parse(&to_json(&file)), Ok(file));
    }

    #[test]
    fn reads_the_minimal_example_of_the_spec() {
        let text = r#"{
          "version": 1,
          "saved_at": {"secs_since_epoch": 1796457600, "nanos_since_epoch": 0},
          "clean_shutdown": true,
          "window": {"monitor": "\\\\.\\DISPLAY1", "position": [120, 80],
                     "size": [1600, 1000], "scale_factor": 1.5,
                     "maximized": false, "fullscreen": false},
          "layout": {"sidebar_open": true, "sidebar_width": 240.0,
                     "sidebar_section": "files", "expanded": []},
          "active_tab": 0,
          "tabs": [{
            "key": "3f9a0c1e7b2d4a55", "profile": "pwsh",
            "cwd": "C:/Users/me/dev/app", "output_lines": 812,
            "blocks": [{
              "command": "npm run dev",
              "started_at": {"secs_since_epoch": 1796457000, "nanos_since_epoch": 0},
              "state": "running", "prompt_line": 790, "output_start": 791, "end_line": 811
            }]
          }]
        }"#;
        let file = parse(text).expect("valid");
        assert_eq!(file.window.monitor.as_deref(), Some(r"\\.\DISPLAY1"));
        assert_eq!(file.layout.sidebar_section, SidebarSection::Files);
        assert_eq!(file.tabs[0].blocks[0].state, CommandState::Running);
        assert_eq!(file.tabs[0].custom_title, None);
        assert_eq!(file.tabs[0].view, None);
    }

    #[test]
    fn unknown_keys_are_ignored_and_missing_ones_default() {
        let text = r#"{
          "version": 1,
          "saved_at": {"secs_since_epoch": 5, "nanos_since_epoch": 0},
          "from_the_future": [1, 2],
          "window": {"size": [800, 600], "hdr": true},
          "tabs": [{"key": "0123456789abcdef", "profile": "zsh", "pinned": true}]
        }"#;
        let file = parse(text).expect("valid");
        assert!(!file.clean_shutdown);
        assert_eq!(file.window.size, (800, 600));
        assert_eq!(file.window.scale_factor, 1.0);
        assert_eq!(file.layout, LayoutSnapshot::default());
        assert_eq!(file.active_tab, 0);
        assert_eq!(file.tabs[0].output_lines, 0);
        assert!(file.tabs[0].blocks.is_empty());
    }

    #[test]
    fn newer_version_is_not_invalid() {
        let text = r#"{"version": 2, "saved_at": "whatever", "tabs": "changed"}"#;
        assert_eq!(parse(text), Err(ParseError::Newer(2)));
    }

    #[test]
    fn invalid_files() {
        for text in [
            "",
            "{",
            "[]",
            r#"{"saved_at": {"secs_since_epoch": 5, "nanos_since_epoch": 0}}"#,
            r#"{"version": "1"}"#,
            r#"{"version": 0, "saved_at": {"secs_since_epoch": 5, "nanos_since_epoch": 0}}"#,
            r#"{"version": 1}"#,
            r#"{"version": 1, "saved_at": {"secs_since_epoch": 5, "nanos_since_epoch": 0},
                "tabs": [{"key": "0123456789abcdef"}]}"#,
            r#"{"version": 1, "saved_at": {"secs_since_epoch": 5, "nanos_since_epoch": 0},
                "layout": {"sidebar_section": "nope"}}"#,
        ] {
            assert!(matches!(parse(text), Err(ParseError::Invalid(_))), "{text}");
        }
    }

    #[test]
    fn new_keys_are_valid_and_distinct() {
        let a = new_key();
        let b = new_key();
        assert!(is_valid_key(&a) && is_valid_key(&b), "{a} {b}");
        assert_ne!(a, b);
    }

    #[test]
    fn ansi_file_only_for_hex_keys() {
        let dir = Path::new("data/session");
        let mut tab = sample().tabs.remove(0);
        assert_eq!(tab.ansi_file(dir), Some(dir.join("3f9a0c1e7b2d4a55.ansi")));
        for key in [
            "../../evil00000000",
            "3f9a0c1e7b2d4a5",
            "3f9a0c1e7b2d4a55x",
            "zzzzzzzzzzzzzzzz",
        ] {
            tab.key = key.to_owned();
            assert_eq!(tab.ansi_file(dir), None, "{key}");
        }
    }

    #[test]
    fn load_missing_valid_corrupt_and_newer() {
        let dir = temp_dir("session-model-load");
        let path = dir.join("session.json");
        let corrupt = dir.join(CORRUPT_FILE_NAME);

        assert!(matches!(load(&path), LoadOutcome::Missing));

        std::fs::write(&path, to_json(&sample())).expect("write");
        match load(&path) {
            LoadOutcome::Loaded(file) => assert_eq!(*file, sample()),
            other => panic!("{other:?}"),
        }

        // An older corrupt copy is replaced.
        std::fs::write(&corrupt, "old").expect("write");
        std::fs::write(&path, "{ not json").expect("write");
        assert!(matches!(
            load(&path),
            LoadOutcome::Corrupt { moved: true, .. }
        ));
        assert!(!path.exists());
        assert_eq!(
            std::fs::read_to_string(&corrupt).expect("read"),
            "{ not json"
        );

        std::fs::write(&path, [0xff, 0xfe, 0x00]).expect("write");
        assert!(matches!(
            load(&path),
            LoadOutcome::Corrupt { moved: true, .. }
        ));

        let newer = r#"{"version": 7}"#;
        std::fs::write(&path, newer).expect("write");
        assert!(matches!(load(&path), LoadOutcome::NewerVersion(7)));
        assert_eq!(std::fs::read_to_string(&path).expect("read"), newer);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn view_snapshot_file_supports_v1_and_multitab() {
        // v1 single-file snapshot deserializes cleanly with empty `tabs`.
        let v1 = r#"{"kind":"file","path":"/tmp/a.rs","top_line":12}"#;
        let parsed: ViewSnapshot = serde_json::from_str(v1).expect("parse v1");
        assert_eq!(
            parsed,
            ViewSnapshot::File {
                path: PathBuf::from("/tmp/a.rs"),
                top_line: 12,
                tabs: Vec::new(),
                active_tab: 0,
            }
        );

        // Multi-tab snapshot round-trips every tab and active index.
        let multi = ViewSnapshot::File {
            path: PathBuf::from("/tmp/b.rs"),
            top_line: 5,
            tabs: vec![
                EditorTabSnapshot {
                    path: PathBuf::from("/tmp/a.rs"),
                    top_line: 12,
                },
                EditorTabSnapshot {
                    path: PathBuf::from("/tmp/b.rs"),
                    top_line: 5,
                },
            ],
            active_tab: 1,
        };
        let json = serde_json::to_string(&multi).expect("serialize");
        let back: ViewSnapshot = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, multi);
    }
}
