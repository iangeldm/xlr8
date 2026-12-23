//! Events sent from background threads (PTY reader, clipboard, config
//! watcher, git worker, tab spawner) to the event loop.

use std::fmt;
use std::path::PathBuf;
use std::time::Instant;

use crate::clipboard::{ClipboardKind, PasteTarget};
use crate::config::code_theme::CodeTheme;
use crate::config::{ConfigWarning, Settings};
use crate::files::tree::{DirEntryInfo, NodeId};
use crate::git::{GitStatus, RepoChanges};
use crate::history::History;
use crate::history::stats::Stats;
use crate::session::TermSession;
use crate::shell::profiles::Profile;
use crate::ui::settings::{Diagnostic, ThemeCard};

/// Monotonically increasing identifier of a tab within the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TabId(pub u64);

/// Custom winit user event.
pub enum UserEvent {
    /// The API client's threads (SPEC 28).
    Api(Box<crate::api::ApiEvent>),
    /// The `sql-*` threads answered (SPEC 37).
    #[cfg(feature = "sql")]
    Sql(Box<crate::sql::SqlEvent>),
    /// The `project-io` thread answered (SPEC 32).
    Project(Box<crate::project::ProjectEvent>),
    /// The `search-io` thread answered (SPEC 35).
    ProjectSearch(Box<crate::project_search::SearchEvent>),
    /// The update check or download (v1.7.1).
    Update(crate::update::UpdateEvent),
    /// Remote (SPEC 29): `remote-ts` or a connection thread.
    Remote(Box<crate::app::RemoteEvent>),
    /// The `ssh-config` thread read `~/.ssh/config` and found `ssh`
    /// (SPEC 36).
    SshConfigLoaded(crate::ssh::config_file::SshScan),
    /// An SSH tab connected, or its connection changed (SPEC 36).
    SshStateChanged(TabId),
    /// The new connection of an SSH tab is up, or could not start.
    SshReconnected {
        id: TabId,
        session: Result<Box<TermSession>, String>,
    },
    /// `ssh` asked again for a secret xlr8 had typed (SPEC 36).
    SshPasswordRejected(TabId),
    /// `ssh` said a port forwarding failed (SPEC 36).
    SshForwardFailed {
        id: TabId,
        failure: crate::ssh::forward::Failure,
    },
    /// «Test Connection» of a profile finished (SPEC 36).
    SshTestDone(String, String),
    /// What the keyring holds for a profile.
    SshSecretsChecked(crate::ui::settings::ssh::SecretStatus),
    /// A private key was picked in the file dialog.
    SshKeyPicked { profile: String, path: PathBuf },
    /// New PTY bytes were processed into the terminal; request a redraw if active.
    PtyOutput(TabId),
    /// The child process exited; close the tab (or window if it was the last).
    PtyExited(TabId),
    /// The session's command log changed (record created or closed, new
    /// cwd). Coalesced like `PtyOutput`.
    CommandLogChanged(TabId),
    /// The child printed the bench end sentinel title (`xlr8 --bench`).
    BenchDone,
    /// A reader found a local server URL in its tab's output (SPEC 14).
    PortDetected { tab: TabId, url: String, port: u16 },
    /// The `port-probe` thread checked a port (SPEC 14).
    PortProbed {
        tab: TabId,
        port: u16,
        listening: bool,
    },
    /// `OSC 9` / `OSC 777;notify` from a tab (SPEC 14).
    Notify {
        tab: TabId,
        title: Option<String>,
        body: String,
    },
    /// The system browser could not open a URL (SPEC 14).
    BrowserOpenFailed(String),
    /// The built-in browser's webview reported something (SPEC 14).
    #[cfg_attr(not(feature = "browser"), allow(dead_code))]
    Browser(u64, crate::browser::view::BrowserEvent),
    /// The `session-store` thread finished the final save (SPEC 14).
    SessionSaved,
    /// The `session-store` thread deleted the saved session (SPEC 14).
    SessionCleared,
    /// Window title set by the child (OSC 0/2).
    Title(TabId, String),
    /// The child reset the window title.
    ResetTitle(TabId),
    /// BEL.
    Bell(TabId),
    /// The `ai-usage` thread read the agents' logs (SPEC 12).
    AiUsageReady(Box<crate::history::ai_usage::AiStats>),
    /// OSC 52 copy request from the child.
    ClipboardStore(TabId, ClipboardKind, String),
    /// Clipboard text read by the clipboard thread for a paste.
    Paste(PasteTarget, String),
    /// config.json or a theme changed: the settings read and resolved by the
    /// watcher thread, their warnings and when the first file event came.
    SettingsReloaded {
        settings: Box<Settings>,
        warnings: Vec<ConfigWarning>,
        changed_at: Instant,
    },
    /// config.json could not be read (syntax or I/O): the last valid
    /// settings stay.
    SettingsError(String),
    /// A file of `code-themes/` changed (SPEC 22).
    CodeThemesChanged,
    /// `settings-worker` read the code themes, with one warning per file or
    /// variant it could not use.
    CodeThemesLoaded {
        themes: Vec<CodeTheme>,
        warnings: Vec<ConfigWarning>,
    },
    /// Background git status query completed for `cwd`.
    GitStatusUpdated {
        generation: u64,
        cwd: PathBuf,
        status: Option<GitStatus>,
    },
    /// A new tab's PTY and shell started in the background `tab-spawn` thread.
    #[allow(dead_code)]
    TabSpawned {
        id: TabId,
        profile: Profile,
        session: Box<TermSession>,
        initial_cwd: Option<PathBuf>,
    },
    /// Spawning a new tab's PTY or shell failed in the background thread.
    #[allow(dead_code)]
    TabSpawnFailed {
        id: TabId,
        profile_name: String,
        error: String,
    },
    /// The `history-store` thread loaded `history.json` and `stats.json`
    /// (or adopted a copy changed outside xlr8). `warnings` are user-facing
    /// problems such as a quarantined corrupt file.
    HistoryLoaded {
        history: Box<History>,
        stats: Box<Stats>,
        warnings: Vec<String>,
    },
    /// The `suggest-worker` refreshed the listing or project files of
    /// `path` in the shared suggestion cache.
    SuggestCacheUpdated { path: PathBuf },
    /// The `suggest-worker` learnt whether a command path of the editor can
    /// run.
    CommandPathChecked,
    /// `Cmd+Q`, Quit from the Dock or the system logging out: the safe
    /// close, as the window's button does.
    #[cfg(target_os = "macos")]
    QuitRequested,
    /// The `suggest-worker` found the git root containing `cwd` (`None`
    /// outside a repo).
    ProjectRootResolved { cwd: PathBuf, root: Option<PathBuf> },
    /// Branches of the repo at `root` listed by the git worker.
    GitRefsUpdated { root: PathBuf, refs: Vec<String> },
    /// `settings-worker` validated the config.json editor text. Ignored
    /// unless `seq` is the last one sent.
    SettingsValidated {
        seq: u64,
        diagnostics: Vec<Diagnostic>,
    },
    /// `settings-worker` read the themes for the settings gallery.
    ThemesLoaded {
        cards: Vec<ThemeCard>,
        warnings: Vec<String>,
    },
    /// `settings-worker` read `config.json` for the config.json page
    /// (`Ok(None)`: the file does not exist).
    ConfigTextLoaded {
        text: Result<Option<String>, String>,
    },
    /// `settings-worker` checked a settings bundle picked for import
    /// (nothing written yet).
    BundleInspected {
        path: PathBuf,
        preview: Result<crate::config::transfer::ImportPreview, String>,
    },
    /// A `settings-worker` job finished with something to tell the user
    /// (shown as a toast).
    SettingsJobDone { message: String, error: bool },
    /// `fs-worker` listed folder `node` of the file tree of `generation`
    /// (SPEC 13). `truncated` entries were left out past the cap.
    DirListed {
        generation: u64,
        node: NodeId,
        entries: Result<Vec<DirEntryInfo>, String>,
        truncated: u32,
    },
    /// The git worker read the branch, upstream, operation, branches, tags,
    /// remotes and stashes of the repo containing `root` (SPEC 17); `None`
    /// outside a repository. Sent just before its `ChangesUpdated`.
    RepoInfoUpdated {
        generation: u64,
        root: PathBuf,
        info: Option<crate::git::RepoInfo>,
    },
    /// The folder dialog of «Clone Repository» answered (`None`:
    /// cancelled) (SPEC 17).
    ScmCloneFolder { url: String, dir: Option<PathBuf> },
    /// `ai-worker` answered (SPEC 17).
    Ai(crate::ai::worker::AiReply),
    /// `scm-worker` finished operation `id` on the repo at `repo` (SPEC 17).
    ScmDone {
        id: u64,
        repo: PathBuf,
        result: Result<crate::scm::ops::ScmReply, crate::scm::ops::ScmError>,
    },
    /// The git worker listed the changes of the repo containing `root`
    /// (SPEC 13); `None` outside a repository.
    ChangesUpdated {
        generation: u64,
        root: PathBuf,
        changes: Option<RepoChanges>,
    },
    /// `fs-worker` indexed more paths of the tree of `generation` for the
    /// filter (relative, `/` separators); `done` ends the walk, `truncated`
    /// says it stopped at the cap (SPEC 13).
    IndexProgress {
        generation: u64,
        paths: Vec<String>,
        done: bool,
        truncated: bool,
    },
    /// `fs-worker` read a file for the viewer (SPEC 13).
    FileLoaded {
        request: u64,
        result: Result<crate::files::document::Document, crate::files::document::OpenError>,
    },
    /// `diff-worker` computed a diff for the diff view (SPEC 13).
    DiffReady {
        request: u64,
        /// The version of the editor's text it was computed on; `None`: the
        /// file on disk.
        version: Option<u64>,
        result: Result<crate::files::diff::DiffModel, crate::files::document::OpenError>,
        /// Both versions of an image, SVG or PDF (SPEC 39).
        media: Option<Box<crate::files::diff::MediaVersions>>,
    },
    /// `fs-worker` searched a viewer document: `(line, start byte, end
    /// byte)` of each match, at most 10 000 (SPEC 13).
    SearchDone {
        request: u64,
        matches: Vec<(u32, u32, u32)>,
    },
    /// `highlight-worker` highlighted these lines of `doc` at buffer `version`;
    /// `plain` says the document is not highlighted at all (no syntax, or too
    /// slow).
    Highlighted {
        doc: u64,
        version: u64,
        lines: Vec<(u32, Vec<crate::files::highlight::StyledSpan>)>,
        plain: bool,
    },
    /// `fs-worker` finished an atomic save for an editor buffer (SPEC 18).
    FileSaved {
        request: u64,
        path: PathBuf,
        version: u64,
        mtime: Option<std::time::SystemTime>,
        error: Option<String>,
    },
    /// `lint-worker` finished in-process syntax validation for `doc` at `version` (SPEC 19).
    LocalDiagnosticsReady {
        doc: crate::lint::DocId,
        version: u64,
        diagnostics: Vec<crate::lint::Diagnostic>,
    },
    /// `lint-worker` found the foldable ranges of `doc` at `version`
    /// (SPEC 22).
    FoldRangesReady {
        doc: crate::lint::DocId,
        version: u64,
        ranges: std::sync::Arc<[crate::files::fold::FoldRange]>,
    },
    /// `lint-worker` read the CSS variables of `doc` at `version` (SPEC 40).
    CssVariablesReady {
        doc: crate::lint::DocId,
        version: u64,
        variables: std::sync::Arc<crate::files::colors::CssVariables>,
    },
    /// `lint-worker` finished an external CLI linter run for `doc` (SPEC 19).
    CliDiagnosticsReady {
        request: u64,
        doc: crate::lint::DocId,
        tool: Option<String>,
        diagnostics: Vec<crate::lint::Diagnostic>,
        error: Option<String>,
    },
    /// `lint-worker` finished formatting `doc` at `version` via stdin/stdout (SPEC 19).
    DocumentFormatted {
        request: u64,
        doc: crate::lint::DocId,
        version: u64,
        tool: String,
        result: Result<String, String>,
    },
    /// `lsp-manager` delivered a language server status, diagnostic, completion,
    /// hover, definition, signature-help or code-action event (SPEC 26).
    Lsp(Box<crate::lsp::manager::LspEvent>),
    /// Background extension status scan or install/uninstall finished (SPEC 26).
    ExtensionsUpdated {
        statuses: Vec<crate::lsp::extensions::ExtensionStatus>,
        toast: Option<(String, bool)>,
        /// The extension an install ended for, and the tool it lacks.
        installed: Option<(&'static str, Option<&'static str>)>,
    },
    /// `editor-detect` found these external editors (SPEC 13).
    EditorsDetected(Vec<crate::files::editors::DetectedEditor>),
    /// A background job has something to tell the user (SPEC 13: reveal,
    /// external editor).
    Toast {
        kind: crate::ui::toast::ToastKind,
        message: String,
    },
    /// `fs-watch` saw entries change in these watched folders (SPEC 13).
    FsChanged {
        dirs: Vec<PathBuf>,
        /// The files behind it, for the language servers (SPEC 40).
        files: Vec<(PathBuf, crate::lsp::protocol::FileChangeType)>,
    },
    /// `fs-worker` finished a CRUD operation on the workspace (SPEC 18).
    FsOpDone {
        request: u64,
        kind: crate::files::ops::FsOpKind,
        result: Result<crate::files::ops::FsOpOutcome, String>,
    },
    /// The `app-usage` sampler thread produced a new CPU / GPU / RAM snapshot.
    AppUsageUpdated(crate::usage::AppUsage),
    /// `media-worker` opened a media file (SPEC 23).
    MediaOpened {
        doc: crate::files::document::DocId,
        details: Box<crate::media::details::MediaDetails>,
        content: crate::media::MediaContent,
    },
    /// `media-worker` rasterized an SVG at the size it is shown (SPEC 23).
    SvgRasterized {
        doc: crate::files::document::DocId,
        request: u64,
        image: crate::media::DecodedImage,
        /// Size of the drawing, in whole units.
        size: (u32, u32),
    },
    /// `media-worker` rendered a PDF page or its thumbnail (SPEC 23).
    PdfPageRendered {
        doc: crate::files::document::DocId,
        request: u64,
        page: u32,
        thumbnail: bool,
        image: crate::media::DecodedImage,
    },
    /// `media-worker` extracted the text of a PDF page (SPEC 23).
    PdfTextReady {
        doc: crate::files::document::DocId,
        page: u32,
        runs: std::sync::Arc<[crate::media::TextRun]>,
    },
    /// `media-worker` decoded the image to copy (SPEC 23): RGBA, straight
    /// alpha.
    CopiedImage {
        width: u32,
        height: u32,
        pixels: Vec<u8>,
    },
    /// `media-worker` could not do a request of `doc` (SPEC 23).
    MediaFailed {
        doc: crate::files::document::DocId,
        error: String,
    },
    /// `markdown-worker` finished parsing a Markdown document (SPEC 24).
    MarkdownParsed {
        doc: crate::files::document::DocId,
        document: std::sync::Arc<crate::markdown::MdDocument>,
    },
    /// `highlight-worker` highlighted a fenced code block for Markdown preview (SPEC 24).
    SnippetHighlighted {
        key: u64,
        lines: Vec<Vec<crate::files::highlight::StyledSpan>>,
    },
    /// `media-worker` or `md-fetch` finished decoding an image for Markdown preview (SPEC 24).
    MarkdownImageReady {
        key: crate::markdown::ImageKey,
        result: Result<crate::media::DecodedImage, String>,
    },
    /// `mermaid-worker` finished rendering a Mermaid diagram for Markdown preview (SPEC 24).
    MermaidRendered {
        hash: u64,
        result: Result<crate::media::DecodedImage, String>,
    },
}

impl fmt::Debug for UserEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UserEvent::Project(event) => f.debug_tuple("Project").field(event).finish(),
            // Never its content: it may carry the user's data.
            #[cfg(feature = "sql")]
            Self::Sql(_) => f.write_str("Sql"),
            UserEvent::ProjectSearch(_) => f.write_str("ProjectSearch"),
            Self::SshReconnected { id, .. } => f.debug_tuple("SshReconnected").field(id).finish(),
            Self::SshPasswordRejected(id) => {
                f.debug_tuple("SshPasswordRejected").field(id).finish()
            }
            Self::SshForwardFailed { id, .. } => {
                f.debug_tuple("SshForwardFailed").field(id).finish()
            }
            Self::SshTestDone(..) => f.write_str("SshTestDone"),
            Self::SshSecretsChecked(_) => f.write_str("SshSecretsChecked"),
            Self::SshKeyPicked { .. } => f.write_str("SshKeyPicked"),
            Self::SshStateChanged(id) => f.debug_tuple("SshStateChanged").field(id).finish(),
            // Host names stay out of the log.
            Self::SshConfigLoaded(scan) => write!(f, "SshConfigLoaded({} hosts)", scan.hosts.len()),
            Self::PtyOutput(id) => f.debug_tuple("PtyOutput").field(id).finish(),
            // Never its content: it may carry what the phone typed.
            Self::Remote(_) => f.write_str("Remote"),
            Self::Update(event) => f.debug_tuple("Update").field(event).finish(),
            Self::MediaOpened { doc, .. } => f
                .debug_struct("MediaOpened")
                .field("doc", doc)
                .finish_non_exhaustive(),
            Self::SvgRasterized { doc, request, .. } => f
                .debug_struct("SvgRasterized")
                .field("doc", doc)
                .field("request", request)
                .finish_non_exhaustive(),
            Self::PdfPageRendered { doc, page, .. } => f
                .debug_struct("PdfPageRendered")
                .field("doc", doc)
                .field("page", page)
                .finish_non_exhaustive(),
            Self::PdfTextReady { doc, page, .. } => f
                .debug_struct("PdfTextReady")
                .field("doc", doc)
                .field("page", page)
                .finish_non_exhaustive(),
            Self::CopiedImage { width, height, .. } => f
                .debug_struct("CopiedImage")
                .field("width", width)
                .field("height", height)
                .finish_non_exhaustive(),
            Self::MediaFailed { doc, error } => f
                .debug_struct("MediaFailed")
                .field("doc", doc)
                .field("error", error)
                .finish(),
            Self::PtyExited(id) => f.debug_tuple("PtyExited").field(id).finish(),
            Self::CommandLogChanged(id) => f.debug_tuple("CommandLogChanged").field(id).finish(),
            Self::BenchDone => f.write_str("BenchDone"),
            Self::SessionSaved => f.write_str("SessionSaved"),
            Self::Notify { tab, title, .. } => f
                .debug_struct("Notify")
                .field("tab", tab)
                .field("title", title)
                .finish_non_exhaustive(),
            Self::BrowserOpenFailed(msg) => f.debug_tuple("BrowserOpenFailed").field(msg).finish(),
            Self::Browser(view, event) => {
                f.debug_tuple("Browser").field(view).field(event).finish()
            }
            Self::PortDetected { tab, port, .. } => f
                .debug_struct("PortDetected")
                .field("tab", tab)
                .field("port", port)
                .finish(),
            Self::PortProbed {
                tab,
                port,
                listening,
            } => f
                .debug_struct("PortProbed")
                .field("tab", tab)
                .field("port", port)
                .field("listening", listening)
                .finish(),
            Self::SessionCleared => f.write_str("SessionCleared"),
            Self::Title(id, title) => f.debug_tuple("Title").field(id).field(title).finish(),
            Self::ResetTitle(id) => f.debug_tuple("ResetTitle").field(id).finish(),
            Self::Bell(id) => f.debug_tuple("Bell").field(id).finish(),
            Self::AiUsageReady(_) => f.write_str("AiUsageReady"),
            Self::ClipboardStore(id, kind, text) => f
                .debug_tuple("ClipboardStore")
                .field(id)
                .field(kind)
                .field(&text.len())
                .finish(),
            Self::Paste(target, text) => f
                .debug_tuple("Paste")
                .field(target)
                .field(&text.len())
                .finish(),
            Self::SettingsReloaded {
                warnings,
                changed_at,
                ..
            } => f
                .debug_struct("SettingsReloaded")
                .field("warnings", &warnings.len())
                .field("changed_at", changed_at)
                .finish_non_exhaustive(),
            Self::SettingsError(err) => f.debug_tuple("SettingsError").field(err).finish(),
            Self::GitStatusUpdated {
                generation,
                cwd,
                status,
            } => f
                .debug_struct("GitStatusUpdated")
                .field("generation", generation)
                .field("cwd", cwd)
                .field("status", status)
                .finish(),
            Self::TabSpawned {
                id,
                profile,
                initial_cwd,
                ..
            } => f
                .debug_struct("TabSpawned")
                .field("id", id)
                .field("profile", &profile.name)
                .field("initial_cwd", initial_cwd)
                .finish_non_exhaustive(),
            Self::TabSpawnFailed {
                id,
                profile_name,
                error,
            } => f
                .debug_struct("TabSpawnFailed")
                .field("id", id)
                .field("profile_name", profile_name)
                .field("error", error)
                .finish(),
            Self::HistoryLoaded {
                history,
                stats,
                warnings,
            } => f
                .debug_struct("HistoryLoaded")
                .field("entries", &history.len())
                .field("executed", &stats.totals.executed)
                .field("warnings", warnings)
                .finish(),
            Self::CommandPathChecked => f.write_str("CommandPathChecked"),
            #[cfg(target_os = "macos")]
            Self::QuitRequested => f.write_str("QuitRequested"),
            Self::SuggestCacheUpdated { path } => f
                .debug_struct("SuggestCacheUpdated")
                .field("path", path)
                .finish(),
            Self::ProjectRootResolved { cwd, root } => f
                .debug_struct("ProjectRootResolved")
                .field("cwd", cwd)
                .field("root", root)
                .finish(),
            Self::GitRefsUpdated { root, refs } => f
                .debug_struct("GitRefsUpdated")
                .field("root", root)
                .field("refs", &refs.len())
                .finish(),
            Self::SettingsValidated { seq, diagnostics } => f
                .debug_struct("SettingsValidated")
                .field("seq", seq)
                .field("diagnostics", &diagnostics.len())
                .finish(),
            Self::CodeThemesChanged => f.write_str("CodeThemesChanged"),
            Self::CodeThemesLoaded { themes, warnings } => f
                .debug_struct("CodeThemesLoaded")
                .field("themes", &themes.len())
                .field("warnings", warnings)
                .finish(),
            Self::ThemesLoaded { cards, warnings } => f
                .debug_struct("ThemesLoaded")
                .field("cards", &cards.len())
                .field("warnings", warnings)
                .finish(),
            Self::ConfigTextLoaded { text } => f
                .debug_struct("ConfigTextLoaded")
                .field("ok", &text.is_ok())
                .finish(),
            Self::BundleInspected { path, preview } => f
                .debug_struct("BundleInspected")
                .field("path", path)
                .field("ok", &preview.is_ok())
                .finish(),
            Self::SettingsJobDone { message, error } => f
                .debug_struct("SettingsJobDone")
                .field("message", message)
                .field("error", error)
                .finish(),
            Self::DirListed {
                generation,
                node,
                entries,
                truncated,
            } => f
                .debug_struct("DirListed")
                .field("generation", generation)
                .field("node", node)
                .field("entries", &entries.as_ref().map(Vec::len))
                .field("truncated", truncated)
                .finish(),
            Self::Ai(reply) => f.debug_tuple("Ai").field(reply).finish(),
            Self::ScmCloneFolder { dir, .. } => {
                f.debug_struct("ScmCloneFolder").field("dir", dir).finish()
            }
            Self::RepoInfoUpdated {
                generation,
                root,
                info,
            } => f
                .debug_struct("RepoInfoUpdated")
                .field("generation", generation)
                .field("root", root)
                .field("head", &info.as_ref().map(|i| &i.head))
                .finish(),
            Self::ScmDone { id, repo, result } => f
                .debug_struct("ScmDone")
                .field("id", id)
                .field("repo", repo)
                .field("result", result)
                .finish(),
            Self::ChangesUpdated {
                generation,
                root,
                changes,
            } => f
                .debug_struct("ChangesUpdated")
                .field("generation", generation)
                .field("root", root)
                .field("files", &changes.as_ref().map(|c| c.files.len()))
                .finish(),
            Self::Api(_) => f.write_str("Api"),
            Self::DiffReady {
                request, result, ..
            } => f
                .debug_struct("DiffReady")
                .field("request", request)
                .field(
                    "result",
                    &result
                        .as_ref()
                        .map(|m| m.hunks.len())
                        .map_err(|e| e.clone()),
                )
                .finish(),
            Self::SearchDone { request, matches } => f
                .debug_struct("SearchDone")
                .field("request", request)
                .field("matches", &matches.len())
                .finish(),
            Self::Highlighted {
                doc,
                version,
                lines,
                plain,
            } => f
                .debug_struct("Highlighted")
                .field("doc", doc)
                .field("version", version)
                .field("lines", &lines.len())
                .field("plain", plain)
                .finish(),
            Self::FileSaved {
                request,
                path,
                version,
                mtime,
                error,
            } => f
                .debug_struct("FileSaved")
                .field("request", request)
                .field("path", path)
                .field("version", version)
                .field("mtime", mtime)
                .field("error", error)
                .finish(),
            Self::FoldRangesReady {
                doc,
                version,
                ranges,
            } => f
                .debug_struct("FoldRangesReady")
                .field("doc", doc)
                .field("version", version)
                .field("ranges", &ranges.len())
                .finish(),
            Self::CssVariablesReady { doc, version, .. } => f
                .debug_struct("CssVariablesReady")
                .field("doc", doc)
                .field("version", version)
                .finish(),
            Self::LocalDiagnosticsReady {
                doc,
                version,
                diagnostics,
            } => f
                .debug_struct("LocalDiagnosticsReady")
                .field("doc", doc)
                .field("version", version)
                .field("count", &diagnostics.len())
                .finish(),
            Self::CliDiagnosticsReady {
                request,
                doc,
                tool,
                diagnostics,
                error,
            } => f
                .debug_struct("CliDiagnosticsReady")
                .field("request", request)
                .field("doc", doc)
                .field("tool", tool)
                .field("count", &diagnostics.len())
                .field("error", error)
                .finish(),
            Self::DocumentFormatted {
                request,
                doc,
                version,
                tool,
                result,
            } => f
                .debug_struct("DocumentFormatted")
                .field("request", request)
                .field("doc", doc)
                .field("version", version)
                .field("tool", tool)
                .field("ok", &result.is_ok())
                .finish(),
            Self::FileLoaded { request, result } => f
                .debug_struct("FileLoaded")
                .field("request", request)
                .field(
                    "result",
                    &result
                        .as_ref()
                        .map(|d| d.line_count())
                        .map_err(|e| e.clone()),
                )
                .finish(),
            Self::IndexProgress {
                generation,
                paths,
                done,
                truncated,
            } => f
                .debug_struct("IndexProgress")
                .field("generation", generation)
                .field("paths", &paths.len())
                .field("done", done)
                .field("truncated", truncated)
                .finish(),
            Self::EditorsDetected(editors) => f
                .debug_tuple("EditorsDetected")
                .field(&editors.len())
                .finish(),
            Self::Toast { kind, message } => f
                .debug_struct("Toast")
                .field("kind", kind)
                .field("message", message)
                .finish(),
            Self::FsChanged { dirs, .. } => {
                f.debug_struct("FsChanged").field("dirs", dirs).finish()
            }
            Self::FsOpDone {
                request,
                kind,
                result,
            } => f
                .debug_struct("FsOpDone")
                .field("request", request)
                .field("kind", kind)
                .field("result", result)
                .finish(),
            Self::AppUsageUpdated(usage) => f.debug_tuple("AppUsageUpdated").field(usage).finish(),
            Self::MarkdownParsed { doc, document } => f
                .debug_struct("MarkdownParsed")
                .field("doc", doc)
                .field("version", &document.version)
                .field("blocks", &document.blocks.len())
                .finish(),
            Self::SnippetHighlighted { key, lines } => f
                .debug_struct("SnippetHighlighted")
                .field("key", key)
                .field("lines", &lines.len())
                .finish(),
            Self::MarkdownImageReady { key, result } => f
                .debug_struct("MarkdownImageReady")
                .field("key", key)
                .field("ok", &result.is_ok())
                .finish(),
            Self::MermaidRendered { hash, result } => f
                .debug_struct("MermaidRendered")
                .field("hash", hash)
                .field("ok", &result.is_ok())
                .finish(),
            Self::Lsp(ev) => f.debug_tuple("Lsp").field(ev).finish(),
            Self::ExtensionsUpdated {
                statuses, toast, ..
            } => f
                .debug_struct("ExtensionsUpdated")
                .field("statuses", &statuses.len())
                .field("toast", &toast.is_some())
                .finish(),
        }
    }
}
