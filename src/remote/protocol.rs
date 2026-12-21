//! Protocol version 3 (SPEC 29, 30, 33): JSON control messages in text frames with
//! the type in `t`, terminal output in binary frames. The fixtures of
//! `tests/fixtures/remote/` are checked here and by the web app.

use serde::{Deserialize, Serialize};

use super::devices::Permission;
use crate::shell::record::CommandState;

pub const PROTOCOL: u32 = 3;
/// The oldest web app still served: it never sends the newer messages.
pub const MIN_PROTOCOL: u32 = 1;

/// Binary frame types.
pub const FRAME_SNAPSHOT: u8 = 0;
pub const FRAME_DATA: u8 = 1;
/// A piece of a file: the request's `seq` where the terminal id goes, then
/// the offset and the file's size, 8 bytes each.
pub const FRAME_FILE: u8 = 2;

/// Limits of a size asked by the phone.
pub const COLS_RANGE: (usize, usize) = (20, 500);
pub const ROWS_RANGE: (usize, usize) = (5, 200);

/// Entries answered to `history`.
pub const HISTORY_ENTRIES: usize = 100;
/// Characters of a `history` filter that are used.
pub const QUERY_CHARS: usize = 200;
/// Commands listed by `blocks`.
pub const BLOCK_ITEMS: usize = 50;
/// Limits of the text answered to `output`; the end is kept.
pub const OUTPUT_LINES: usize = 500;
pub const OUTPUT_BYTES: usize = 256 * 1024;
/// Entries of a folder that are listed.
pub const LIST_ENTRIES: usize = 2_000;
/// Bytes of a file sent per request, and the biggest file that is sent.
pub const FILE_CHUNK: usize = 256 * 1024;
pub const FILE_LIMIT: u64 = 200 * 1024 * 1024;
/// Bytes of a diff that are sent, and commits of the graph.
pub const DIFF_BYTES: usize = 512 * 1024;
pub const GRAPH_COMMITS: usize = 200;

/// `[type][terminal id, 8 bytes big endian][content]`.
pub fn output_frame(kind: u8, tab: u64, content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(content.len() + 9);
    out.push(kind);
    out.extend_from_slice(&tab.to_be_bytes());
    out.extend_from_slice(content);
    out
}

/// A key pressed on the phone. xlr8 encodes it for the terminal's mode.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyPress {
    /// One character, or a name: `Enter`, `Tab`, `Escape`, `Backspace`,
    /// `Delete`, `Insert`, `Home`, `End`, `PageUp`, `PageDown`, `ArrowUp`,
    /// `ArrowDown`, `ArrowLeft`, `ArrowRight`, `F1`…`F12`.
    pub key: String,
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub alt: bool,
    #[serde(default)]
    pub shift: bool,
}

/// A registration of the lock credential.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewCredential {
    pub id: String,
    /// base64, uncompressed P-256 point.
    pub public_key: String,
}

/// Client → server.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case", deny_unknown_fields)]
pub enum ClientMsg {
    Pair {
        protocol: u32,
        code: String,
        name: String,
        public_key: String,
    },
    Auth {
        protocol: u32,
        device_id: String,
        signature: String,
        /// Sent once after the user renames the device on the phone.
        #[serde(default)]
        name: Option<String>,
    },
    Unlock {
        authenticator_data: String,
        client_data: String,
        signature: String,
    },
    LockSet {
        seq: u64,
        /// `null` removes the lock.
        credential: Option<NewCredential>,
    },
    Open {
        seq: u64,
        tab: u64,
    },
    Leave {
        seq: u64,
    },
    Key {
        seq: u64,
        tab: u64,
        press: KeyPress,
    },
    Run {
        seq: u64,
        tab: u64,
        text: String,
    },
    Paste {
        seq: u64,
        tab: u64,
        text: String,
    },
    Fit {
        seq: u64,
        tab: u64,
        cols: usize,
        rows: usize,
    },
    Unfit {
        seq: u64,
    },
    New {
        seq: u64,
        /// The group to add to; `null` makes a new one.
        group: Option<u64>,
        profile: String,
    },
    Close {
        seq: u64,
        tab: u64,
    },
    History {
        seq: u64,
        tab: u64,
        query: String,
    },
    /// Turns the block list of a terminal on or off.
    Blocks {
        seq: u64,
        tab: u64,
        on: bool,
    },
    Output {
        seq: u64,
        tab: u64,
        block: u64,
    },
    /// The wheel over a full-screen program; positive scrolls up.
    Scroll {
        seq: u64,
        tab: u64,
        lines: i32,
    },
    /// A folder of the terminal's project; `path` is relative to it.
    List {
        seq: u64,
        tab: u64,
        path: String,
    },
    /// A piece of a file, from `offset`.
    Read {
        seq: u64,
        tab: u64,
        path: String,
        offset: u64,
    },
    /// The changed files of the terminal's repository.
    Changes {
        seq: u64,
        tab: u64,
    },
    Diff {
        seq: u64,
        tab: u64,
        path: String,
        staged: bool,
        /// The diff in this commit instead of the working tree.
        commit: Option<String>,
    },
    /// The commit graph.
    Log {
        seq: u64,
        tab: u64,
    },
    Commit {
        seq: u64,
        tab: u64,
        hash: String,
    },
    /// Saved commands, tasks and `.env` of the terminal's project.
    Project {
        seq: u64,
        tab: u64,
    },
    /// The ports xlr8's terminals listen on.
    Ports {
        seq: u64,
    },
    Share {
        seq: u64,
        port: u16,
    },
    Unshare {
        seq: u64,
        port: u16,
    },
    Kill {
        seq: u64,
        port: u16,
    },
}

impl ClientMsg {
    pub fn parse(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }

    /// The `seq` of a message with an effect.
    pub fn seq(&self) -> Option<u64> {
        match self {
            Self::Pair { .. } | Self::Auth { .. } | Self::Unlock { .. } => None,
            Self::LockSet { seq, .. }
            | Self::Open { seq, .. }
            | Self::Leave { seq }
            | Self::Key { seq, .. }
            | Self::Run { seq, .. }
            | Self::Paste { seq, .. }
            | Self::Fit { seq, .. }
            | Self::Unfit { seq }
            | Self::New { seq, .. }
            | Self::Close { seq, .. }
            | Self::History { seq, .. }
            | Self::Blocks { seq, .. }
            | Self::Output { seq, .. }
            | Self::Scroll { seq, .. }
            | Self::List { seq, .. }
            | Self::Read { seq, .. }
            | Self::Changes { seq, .. }
            | Self::Diff { seq, .. }
            | Self::Log { seq, .. }
            | Self::Commit { seq, .. }
            | Self::Project { seq, .. }
            | Self::Ports { seq }
            | Self::Share { seq, .. }
            | Self::Unshare { seq, .. }
            | Self::Kill { seq, .. } => Some(*seq),
        }
    }

    /// Whether a read-only device may send it.
    pub fn read_only_allowed(&self) -> bool {
        matches!(
            self,
            Self::Open { .. }
                | Self::Leave { .. }
                | Self::LockSet { .. }
                | Self::Blocks { .. }
                | Self::Output { .. }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionInfo {
    pub tab: u64,
    pub title: String,
    pub profile: String,
    pub cwd: String,
    /// The command running now, if any.
    pub command: Option<String>,
    /// The terminal has output the PC has not shown.
    pub activity: bool,
    /// The logo the PC shows for it (SPEC 33), as `Brand::name`.
    pub brand: Option<String>,
    /// An SSH tab (SPEC 36): Files, changes and project are not offered.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ssh: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GroupInfo {
    pub group: u64,
    pub name: String,
    pub sessions: Vec<SessionInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ThemeColors {
    pub background: String,
    pub foreground: String,
    pub cursor: String,
    pub selection: String,
    /// The 8 normal and 8 bright ANSI colors.
    pub ansi: Vec<String>,
    pub panel: String,
    pub border: String,
    pub muted: String,
    pub accent: String,
    pub dark: bool,
}

/// A command of the history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HistoryItem {
    pub command: String,
    /// Used before in the open terminal's project.
    pub project: bool,
}

/// A command of a terminal's blocks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BlockItem {
    pub id: u64,
    pub command: String,
    pub state: CommandState,
    pub exit: Option<i32>,
    /// `null` while running.
    pub duration_ms: Option<u64>,
    pub cwd: String,
}

/// One entry of a folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DirEntry {
    pub name: String,
    pub dir: bool,
    pub size: u64,
}

/// A changed file: `A`, `M`, `D`, `R`, `U` (untracked) or `C` (conflict)
/// per side, with its `(+, −)` lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChangeItem {
    pub path: String,
    pub staged: Option<String>,
    pub unstaged: Option<String>,
    pub staged_stat: Option<(u32, u32)>,
    pub unstaged_stat: Option<(u32, u32)>,
}

/// A row of the commit graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GraphItem {
    pub hash: String,
    pub subject: String,
    pub author: String,
    /// Unix seconds.
    pub time: i64,
    pub refs: Vec<String>,
    pub lane: u16,
    /// `[from lane, to lane, kind]`: 0 passes, 1 into the dot, 2 out of it.
    pub edges: Vec<[u16; 3]>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommitItem {
    pub path: String,
    pub stat: Option<(u32, u32)>,
}

/// Something the project can run: a saved command or a task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectItem {
    pub group: String,
    pub name: String,
    /// With its `{{variables}}`.
    pub command: String,
    pub defaults: std::collections::BTreeMap<String, String>,
}

/// A listening port of one of xlr8's terminals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PortItem {
    pub port: u16,
    pub process: String,
    pub terminal: String,
    pub shared: bool,
}

/// Server → client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ServerMsg {
    Challenge {
        protocol: u32,
        nonce: String,
        host: String,
    },
    PairResult {
        ok: bool,
        device_id: Option<String>,
        error: Option<String>,
    },
    Unlock {
        challenge: String,
        credential_id: String,
    },
    Ready {
        device_id: String,
        permission: Permission,
        lock: bool,
        /// The PC's name.
        pc: String,
    },
    Theme(ThemeColors),
    Sessions {
        groups: Vec<GroupInfo>,
        profiles: Vec<String>,
    },
    Size {
        tab: u64,
        cols: usize,
        rows: usize,
        /// The phone set this size.
        fitted: bool,
    },
    History {
        seq: u64,
        entries: Vec<HistoryItem>,
        /// Paused or turned off: nothing new is being recorded.
        paused: bool,
    },
    Blocks {
        tab: u64,
        /// Without shell integration there are no blocks.
        integrated: bool,
        /// Oldest first.
        items: Vec<BlockItem>,
    },
    Output {
        seq: u64,
        tab: u64,
        block: u64,
        text: String,
        /// Only the end is here.
        truncated: bool,
        /// It already left the terminal's history.
        gone: bool,
    },
    Dir {
        seq: u64,
        /// The name of the project's folder.
        root: String,
        path: String,
        entries: Vec<DirEntry>,
        /// Some entries were left out.
        truncated: bool,
    },
    Changes {
        seq: u64,
        branch: String,
        files: Vec<ChangeItem>,
    },
    Diff {
        seq: u64,
        path: String,
        text: String,
        truncated: bool,
    },
    Log {
        seq: u64,
        commits: Vec<GraphItem>,
    },
    Commit {
        seq: u64,
        hash: String,
        message: String,
        files: Vec<CommitItem>,
    },
    Project {
        seq: u64,
        items: Vec<ProjectItem>,
        /// Keys of the `.env` example that `.env` lacks.
        missing: Vec<String>,
    },
    Ports {
        seq: u64,
        /// «Share local servers» is on.
        sharing: bool,
        /// The PC's name in the tailnet.
        host: String,
        ports: Vec<PortItem>,
    },
    Closed {
        reason: String,
    },
    Error {
        seq: Option<u64>,
        code: String,
        message: String,
    },
}

impl ServerMsg {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn error(seq: Option<u64>, code: &str, message: &str) -> Self {
        Self::Error {
            seq,
            code: code.to_owned(),
            message: message.to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fixtures the web app checks too.
    const CLIENT: &str = include_str!("../../tests/fixtures/remote/client.json");
    const SERVER: &str = include_str!("../../tests/fixtures/remote/server.json");

    #[test]
    fn client_fixtures_parse() {
        let list: Vec<serde_json::Value> = serde_json::from_str(CLIENT).unwrap();
        assert_eq!(list.len(), 28);
        for value in list {
            let msg = ClientMsg::parse(&value.to_string());
            assert!(msg.is_some(), "{value}");
        }
    }

    #[test]
    fn server_messages_match_the_fixtures() {
        let text = |s: &str| s.to_owned();
        let built = [
            ServerMsg::Challenge {
                protocol: PROTOCOL,
                nonce: text("bm9uY2U="),
                host: text("pc.tail.ts.net:8443"),
            },
            ServerMsg::PairResult {
                ok: true,
                device_id: Some(text("d_00")),
                error: None,
            },
            ServerMsg::Unlock {
                challenge: text("Y2hhbGxlbmdl"),
                credential_id: text("Y3JlZA=="),
            },
            ServerMsg::Ready {
                device_id: text("d_00"),
                permission: Permission::ReadOnly,
                lock: false,
                pc: text("pc"),
            },
            ServerMsg::Theme(ThemeColors {
                background: text("#000000"),
                foreground: text("#ffffff"),
                cursor: text("#ffffff"),
                selection: text("#333333"),
                ansi: vec![text("#000000"); 16],
                panel: text("#111111"),
                border: text("#222222"),
                muted: text("#888888"),
                accent: text("#5599ff"),
                dark: true,
            }),
            ServerMsg::Sessions {
                groups: vec![GroupInfo {
                    group: 1,
                    name: text("xlr8"),
                    sessions: vec![SessionInfo {
                        tab: 2,
                        title: text("pwsh"),
                        profile: text("PowerShell"),
                        cwd: text("C:\\dev"),
                        command: Some(text("npm run dev")),
                        activity: false,
                        brand: Some(text("pnpm")),
                        ssh: false,
                    }],
                }],
                profiles: vec![text("PowerShell")],
            },
            ServerMsg::Size {
                tab: 2,
                cols: 80,
                rows: 24,
                fitted: false,
            },
            ServerMsg::History {
                seq: 11,
                entries: vec![HistoryItem {
                    command: text("cargo test"),
                    project: true,
                }],
                paused: false,
            },
            ServerMsg::Blocks {
                tab: 2,
                integrated: true,
                items: vec![BlockItem {
                    id: 3,
                    command: text("cargo test"),
                    state: CommandState::Failed,
                    exit: Some(101),
                    duration_ms: Some(1500),
                    cwd: text("C:\\dev"),
                }],
            },
            ServerMsg::Output {
                seq: 13,
                tab: 2,
                block: 3,
                text: text("test result: FAILED"),
                truncated: false,
                gone: false,
            },
            ServerMsg::Dir {
                seq: 15,
                root: text("xlr8"),
                path: text("src"),
                entries: vec![DirEntry {
                    name: text("main.rs"),
                    dir: false,
                    size: 120,
                }],
                truncated: false,
            },
            ServerMsg::Changes {
                seq: 17,
                branch: text("main"),
                files: vec![ChangeItem {
                    path: text("src/main.rs"),
                    staged: None,
                    unstaged: Some(text("M")),
                    staged_stat: None,
                    unstaged_stat: Some((2, 1)),
                }],
            },
            ServerMsg::Diff {
                seq: 18,
                path: text("src/main.rs"),
                text: text("@@ -1 +1 @@"),
                truncated: false,
            },
            ServerMsg::Log {
                seq: 19,
                commits: vec![GraphItem {
                    hash: text("abcd1234"),
                    subject: text("first"),
                    author: text("me"),
                    time: 0,
                    refs: vec![text("HEAD"), text("main")],
                    lane: 0,
                    edges: vec![[0, 0, 2]],
                }],
            },
            ServerMsg::Commit {
                seq: 20,
                hash: text("abcd1234"),
                message: text("first"),
                files: vec![CommitItem {
                    path: text("a.txt"),
                    stat: Some((1, 0)),
                }],
            },
            ServerMsg::Project {
                seq: 21,
                items: vec![ProjectItem {
                    group: text("package.json"),
                    name: text("dev"),
                    command: text("pnpm dev"),
                    defaults: Default::default(),
                }],
                missing: vec![text("PORT")],
            },
            ServerMsg::Ports {
                seq: 22,
                sharing: true,
                host: text("pc.tail.ts.net"),
                ports: vec![PortItem {
                    port: 3000,
                    process: text("node"),
                    terminal: text("pnpm dev"),
                    shared: false,
                }],
            },
            ServerMsg::Closed {
                reason: text("replaced"),
            },
            ServerMsg::error(Some(4), "read_only", "This device can only watch"),
        ];
        let built: Vec<serde_json::Value> = built
            .iter()
            .map(|m| serde_json::from_str(&m.to_json()).unwrap())
            .collect();
        let fixtures: Vec<serde_json::Value> = serde_json::from_str(SERVER).unwrap();
        assert_eq!(built, fixtures);
    }

    #[test]
    fn unknown_messages_are_refused() {
        for bad in [
            r#"{"t":"nope"}"#,
            r#"{"t":"leave"}"#,
            r#"{"t":"leave","seq":1,"extra":2}"#,
            "[]",
            "",
        ] {
            assert!(ClientMsg::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn output_frames() {
        assert_eq!(
            output_frame(FRAME_DATA, 258, b"hi"),
            [1, 0, 0, 0, 0, 0, 0, 1, 2, b'h', b'i']
        );
    }
}
