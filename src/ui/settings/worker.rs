//! `settings-worker` thread (SPEC 10): every read and write of `config.json`
//! and theme files made by the settings screen happens here, never on the UI
//! thread. Writes go to disk only; the `config-watch` thread then reloads and
//! sends `SettingsReloaded` (one application path).
//!
//! - Patches are coalesced by path and written at most once every
//!   [`PATCH_INTERVAL`].
//! - Theme writes are debounced per file by [`THEME_DEBOUNCE`].
//! - `Validate` runs `parse_config` (the reload rules) and answers with
//!   diagnostics tagged with the request's `seq`.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::config::init::write_atomic;
use crate::config::parse_config;
use crate::config::patch::{self, ConfigPatch, PatchError};
use crate::config::paths::Paths;
use crate::config::theme::Theme;
use crate::event::UserEvent;
use crate::files::snippets::{self, UserSnippet};

use super::transfer::{self, DialogFuture, DialogKind};
use super::{Diagnostic, Severity, ThemeCard};

/// Minimum time between two writes of `config.json` from patches.
pub const PATCH_INTERVAL: Duration = Duration::from_millis(50);
/// Quiet time after the last edit of a theme before it is written.
pub const THEME_DEBOUNCE: Duration = Duration::from_millis(300);

/// Toast shown when a control cannot be applied because `config.json` does
/// not parse.
pub const SYNTAX_ERROR_TOAST: &str =
    "config.json has a syntax error — fix it in the config.json page";

pub enum SettingsJob {
    Patch(ConfigPatch),
    Validate {
        seq: u64,
        text: String,
    },
    SaveConfigText(String),
    /// Reads `config.json` for the config.json page.
    LoadConfigText,
    LoadThemes,
    /// Reads the bundled and user code themes (SPEC 22).
    LoadCodeThemes,
    /// Shows `code-themes/` in the file manager, creating it first.
    OpenCodeThemesFolder,
    WriteTheme {
        file: PathBuf,
        theme: Theme,
    }, // debounced 300 ms per file
    /// Writes `theme` (renamed) to the file of its new name and removes
    /// `from`.
    RenameTheme {
        from: PathBuf,
        theme: Theme,
    },
    DeleteTheme(PathBuf),
    /// A dialog created on the UI thread (Windows, macOS): awaited on a
    /// short-lived thread, then its file is exported or imported.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    AwaitDialog(DialogKind, DialogFuture),
    /// Linux: the dialog is created here through the xdg portal, or the
    /// `data_dir/exports/` fallback is used.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    OpenDialog(DialogKind),
    /// `Import` in the import summary.
    ImportBundle(PathBuf),
    OpenConfigFolder,
}

/// The UI sink, shared with the dialog threads.
type SharedSink = Arc<Mutex<Box<dyn Fn(UserEvent) -> bool + Send>>>;

fn deliver(sink: &SharedSink, event: UserEvent) -> bool {
    sink.lock().map(|send| send(event)).unwrap_or(false)
}

/// Handle to the lazily-started `settings-worker` thread. Dropping it stops
/// the thread after pending writes are flushed (if it was ever started).
pub struct SettingsWorker {
    init: Mutex<Option<(Paths, SharedSink)>>,
    worker: OnceLock<Option<(Sender<SettingsJob>, JoinHandle<()>)>>,
}

impl SettingsWorker {
    /// Creates a lazy handle; the `settings-worker` thread starts on the first
    /// [`SettingsWorker::send`] call so startup spawns no unused thread.
    pub fn spawn(paths: Paths, sink: impl Fn(UserEvent) -> bool + Send + 'static) -> Option<Self> {
        let shared: SharedSink = Arc::new(Mutex::new(Box::new(sink)));
        Some(Self {
            init: Mutex::new(Some((paths, shared))),
            worker: OnceLock::new(),
        })
    }

    fn sender(&self) -> Option<&Sender<SettingsJob>> {
        self.worker
            .get_or_init(|| {
                let (paths, shared) = self.init.lock().ok()?.take()?;
                let (tx, rx) = mpsc::channel();
                let thread = std::thread::Builder::new()
                    .name("settings-worker".to_owned())
                    .spawn(move || run(&paths, &rx, &shared))
                    .map_err(|err| {
                        log::warn!("settings: cannot start the settings-worker thread: {err}")
                    })
                    .ok()?;
                Some((tx, thread))
            })
            .as_ref()
            .map(|(tx, _)| tx)
    }

    pub fn send(&self, job: SettingsJob) {
        let Some(tx) = self.sender() else {
            log::warn!("settings: the settings-worker thread is unavailable; change dropped");
            return;
        };
        if tx.send(job).is_err() {
            log::warn!("settings: the settings-worker thread is gone; change dropped");
        }
    }
}

fn run(paths: &Paths, rx: &Receiver<SettingsJob>, shared: &SharedSink) {
    let send = |event| deliver(shared, event);
    let sink: &dyn Fn(UserEvent) -> bool = &send;
    let mut pending = Pending::default();
    loop {
        let received = match pending.deadline() {
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(deadline) => rx.recv_timeout(deadline.saturating_duration_since(Instant::now())),
        };
        let mut alive = true;
        match received {
            Ok(job) => alive = handle(paths, job, &mut pending, shared),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                // Flush what is pending before the thread ends.
                let now = Instant::now() + THEME_DEBOUNCE + PATCH_INTERVAL;
                flush(paths, &mut pending, now, sink);
                return;
            }
        }
        if !flush(paths, &mut pending, Instant::now(), sink) || !alive {
            return;
        }
    }
}

/// Runs one job. Returns `false` once the UI is gone.
fn handle(paths: &Paths, job: SettingsJob, pending: &mut Pending, shared: &SharedSink) -> bool {
    let send = |event| deliver(shared, event);
    let sink: &dyn Fn(UserEvent) -> bool = &send;
    match job {
        SettingsJob::AwaitDialog(kind, future) => {
            let (paths, shared) = (paths.clone(), Arc::clone(shared));
            spawn_dialog(move || {
                let path = pollster::block_on(future).map(|h| h.path().to_path_buf());
                finish_dialog(&paths, kind, path, false, &shared);
            });
            true
        }
        SettingsJob::OpenDialog(kind) => {
            let (paths, shared) = (paths.clone(), Arc::clone(shared));
            spawn_dialog(move || {
                if transfer::portal_available() {
                    let future = transfer::dialog_future::<NoParent>(&kind, None);
                    let path = pollster::block_on(future).map(|h| h.path().to_path_buf());
                    finish_dialog(&paths, kind, path, false, &shared);
                } else if matches!(
                    kind,
                    DialogKind::ExportSettings(_) | DialogKind::ExportTheme(_)
                ) {
                    let ts = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_secs());
                    let path = transfer::fallback_path(&paths.data_dir, &kind, ts);
                    if let Some(dir) = path.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    finish_dialog(&paths, kind, Some(path), true, &shared);
                } else {
                    deliver(
                        &shared,
                        UserEvent::SettingsJobDone {
                            message: "No file dialog available (xdg-desktop-portal is not running); cannot pick a file to import".to_owned(),
                            error: true,
                        },
                    );
                }
            });
            true
        }
        SettingsJob::ImportBundle(src) => {
            // The bundle is the latest intent: pending patches go first.
            if !force_patches(paths, pending, sink) {
                return false;
            }
            let result = crate::config::transfer::import(paths, &src)
                .map(|report| {
                    let bak = if report.backups.is_empty() {
                        String::new()
                    } else {
                        format!(" ({} backups kept as .bak)", report.backups.len())
                    };
                    format!("Settings imported from {}{bak}", src.display())
                })
                .map_err(|err| format!("Import failed: {err}"));
            notify(result, sink)
        }
        SettingsJob::OpenConfigFolder => {
            let dir = &paths.config_dir;
            match open::that_detached(dir) {
                Ok(()) => true,
                Err(err) => sink(UserEvent::SettingsJobDone {
                    message: format!("Cannot open the config folder ({err}): {}", dir.display()),
                    error: true,
                }),
            }
        }
        SettingsJob::OpenCodeThemesFolder => {
            let dir = paths.code_themes_dir();
            match std::fs::create_dir_all(&dir).and_then(|()| open::that_detached(&dir)) {
                Ok(()) => true,
                Err(err) => sink(UserEvent::SettingsJobDone {
                    message: format!(
                        "Cannot open the code themes folder ({err}): {}",
                        dir.display()
                    ),
                    error: true,
                }),
            }
        }
        SettingsJob::Patch(patch) => {
            pending.push_patch(patch, Instant::now());
            true
        }
        SettingsJob::WriteTheme { file, theme } => {
            pending.push_theme(file, theme, Instant::now());
            true
        }
        SettingsJob::Validate { seq, text } => sink(UserEvent::SettingsValidated {
            seq,
            diagnostics: validate(&text),
        }),
        SettingsJob::LoadConfigText => {
            let text = read_optional(&paths.config_file()).map_err(|err| err.to_string());
            sink(UserEvent::ConfigTextLoaded { text })
        }
        SettingsJob::LoadThemes => {
            let (themes, warnings) = crate::config::theme::load_gallery(&paths.themes_dir());
            let cards = themes
                .into_iter()
                .map(|(theme, file)| ThemeCard {
                    bundled: file.is_none(),
                    theme: std::sync::Arc::new(theme),
                    file,
                })
                .collect();
            sink(UserEvent::ThemesLoaded { cards, warnings })
        }
        SettingsJob::LoadCodeThemes => {
            let mut warnings = Vec::new();
            let themes =
                crate::config::code_theme::load_all(&paths.code_themes_dir(), &mut warnings);
            sink(UserEvent::CodeThemesLoaded { themes, warnings })
        }
        SettingsJob::RenameTheme { from, theme } => {
            // A debounced write of the old file must not bring it back.
            pending.themes.retain(|(f, _, _)| *f != from);
            let result = rename_theme(paths, &from, &theme);
            // A patch of `theme` sent with the rename lands after the file.
            if !force_patches(paths, pending, sink) {
                return false;
            }
            report(result, sink)
        }
        SettingsJob::DeleteTheme(file) => {
            // `theme` moves to xlr8 Dark (queued patch) before the file goes.
            if !force_patches(paths, pending, sink) {
                return false;
            }
            pending.themes.retain(|(f, _, _)| *f != file);
            let result = std::fs::remove_file(&file)
                .map_err(|err| format!("Cannot delete {}: {err}", file.display()));
            report(result, sink)
        }
        SettingsJob::SaveConfigText(text) => match save_config_text(paths, &text) {
            Ok(()) => true,
            Err(message) => sink(UserEvent::SettingsJobDone {
                message,
                error: true,
            }),
        },
    }
}

/// Dialogs wait on their own thread so the queue keeps running.
fn spawn_dialog(work: impl FnOnce() + Send + 'static) {
    if let Err(err) = std::thread::Builder::new()
        .name("settings-dialog".to_owned())
        .spawn(work)
    {
        log::warn!("settings: cannot start a dialog thread: {err}");
    }
}

/// A window type for dialogs without a parent window (Linux worker).
type NoParent = winit::window::Window;

/// Does what the dialog was for with the picked `path` (`None`: cancelled).
fn finish_dialog(
    paths: &Paths,
    kind: DialogKind,
    path: Option<PathBuf>,
    fallback: bool,
    shared: &SharedSink,
) {
    let Some(path) = path else {
        return;
    };
    let note = if fallback {
        " (no file dialog available)"
    } else {
        ""
    };
    let event = match kind {
        DialogKind::ExportSettings(options) => {
            let result = crate::config::transfer::export(paths, &path, options)
                .map(|r| {
                    let mut extra = Vec::new();
                    if r.history {
                        extra.push("history".to_owned());
                    }
                    if r.stats {
                        extra.push("statistics".to_owned());
                    }
                    let extra = if extra.is_empty() {
                        String::new()
                    } else {
                        format!(", {}", extra.join(", "))
                    };
                    let skipped = if r.skipped.is_empty() {
                        String::new()
                    } else {
                        format!("; skipped: {}", r.skipped.join(", "))
                    };
                    format!(
                        "Settings exported to {}{note} ({} themes{extra}){skipped}",
                        r.path.display(),
                        r.themes
                    )
                })
                .map_err(|err| format!("Export failed: {err}"));
            done(result)
        }
        DialogKind::ImportSettings => {
            let preview =
                crate::config::transfer::inspect(paths, &path).map_err(|err| err.to_string());
            UserEvent::BundleInspected { path, preview }
        }
        DialogKind::ExportTheme(theme) => {
            let result = write_theme(&path, &theme)
                .map(|()| {
                    format!(
                        "Theme \"{}\" exported to {}{note}",
                        theme.name,
                        path.display()
                    )
                })
                .map_err(|err| format!("Cannot write {}: {err}", path.display()));
            done(result)
        }
        DialogKind::ImportTheme => done(
            import_theme(paths, &path)
                .map(|name| format!("Theme \"{name}\" imported"))
                .map_err(|err| format!("Cannot import {}: {err}", path.display())),
        ),
    };
    deliver(shared, event);
}

fn done(result: Result<String, String>) -> UserEvent {
    match result {
        Ok(message) => UserEvent::SettingsJobDone {
            message,
            error: false,
        },
        Err(message) => UserEvent::SettingsJobDone {
            message,
            error: true,
        },
    }
}

/// A success or an error as a toast. Returns `false` once the UI is gone.
fn notify(result: Result<String, String>, sink: &dyn Fn(UserEvent) -> bool) -> bool {
    sink(done(result))
}

/// Copies a theme file into `themes/`: validated first (nothing written on
/// error); a name already in use becomes `<name> (2)`. Returns the name.
pub fn import_theme(paths: &Paths, src: &Path) -> Result<String, String> {
    let text = std::fs::read_to_string(src).map_err(|err| err.to_string())?;
    let mut value: serde_json::Value =
        serde_json::from_str(&text).map_err(|err| err.to_string())?;
    let name = value
        .get("name")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .ok_or("the theme has no \"name\"")?
        .to_owned();
    crate::config::theme::parse_theme(&text, &mut Vec::new()).map_err(|err| err.to_string())?;
    let dir = paths.themes_dir();
    let (existing, _) = crate::config::theme::load_gallery(&dir);
    let taken: Vec<String> = existing.into_iter().map(|(t, _)| t.name).collect();
    let name = crate::config::theme::unique_name(&name, &taken);
    value["name"] = serde_json::Value::from(name.clone());
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let files = crate::config::theme::theme_files(&dir);
    let file = crate::config::theme::theme_file(&dir, &name, &files, None);
    let mut out = serde_json::to_vec_pretty(&value).map_err(|err| err.to_string())?;
    out.push(b'\n');
    write_atomic(&file, &out).map_err(|err| format!("{}: {err}", file.display()))?;
    Ok(name)
}

/// Writes the pending patches now, whatever their interval.
fn force_patches(paths: &Paths, pending: &mut Pending, sink: &dyn Fn(UserEvent) -> bool) -> bool {
    let Some(patches) = pending.take_patches(Instant::now() + PATCH_INTERVAL * 2) else {
        return true;
    };
    pending.wrote(Instant::now());
    match write_patches(paths, &patches) {
        Ok(()) => true,
        Err(message) => sink(UserEvent::SettingsJobDone {
            message,
            error: true,
        }),
    }
}

/// An error becomes a toast. Returns `false` once the UI is gone.
fn report(result: Result<(), String>, sink: &dyn Fn(UserEvent) -> bool) -> bool {
    match result {
        Ok(()) => true,
        Err(message) => {
            log::warn!("settings: {message}");
            sink(UserEvent::SettingsJobDone {
                message,
                error: true,
            })
        }
    }
}

/// Moves a user theme to the file of its new name (`<slug>.json`).
fn rename_theme(paths: &Paths, from: &Path, theme: &Theme) -> Result<(), String> {
    let dir = paths.themes_dir();
    let files = crate::config::theme::theme_files(&dir);
    let target = crate::config::theme::theme_file(&dir, &theme.name, &files, Some(from));
    write_theme(&target, theme)
        .map_err(|err| format!("Cannot write {}: {err}", target.display()))?;
    if target != from {
        std::fs::remove_file(from)
            .map_err(|err| format!("Cannot remove {}: {err}", from.display()))?;
    }
    Ok(())
}

/// Writes whatever is due. Returns `false` once the UI is gone.
fn flush(
    paths: &Paths,
    pending: &mut Pending,
    now: Instant,
    sink: &dyn Fn(UserEvent) -> bool,
) -> bool {
    for (file, theme) in pending.take_themes(now) {
        if let Err(err) = write_theme(&file, &theme) {
            log::warn!("settings: cannot write {}: {err}", file.display());
            if !sink(UserEvent::SettingsJobDone {
                message: format!("Cannot write {}: {err}", file.display()),
                error: true,
            }) {
                return false;
            }
        }
    }
    if let Some(patches) = pending.take_patches(now) {
        pending.wrote(now);
        if let Err(message) = write_patches(paths, &patches) {
            log::warn!("settings: {message}");
            return sink(UserEvent::SettingsJobDone {
                message,
                error: true,
            });
        }
    }
    true
}

/// Applies `patches` to `config.json` (created when missing). A leading
/// `ResetAll` first keeps the current file as `config.json.bak` and ignores
/// its contents, so a reset works even when the file does not parse.
pub fn write_patches(paths: &Paths, patches: &[ConfigPatch]) -> Result<(), String> {
    // The import of snippets writes from its own thread: one at a time, or a
    // change made in between would be lost.
    static WRITING: Mutex<()> = Mutex::new(());
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let file = paths.config_file();
    let reset = patches.first() == Some(&ConfigPatch::ResetAll);
    let current = if reset {
        backup(&file).map_err(|err| format!("Cannot back up config.json: {err}"))?;
        // A reset works on a broken file too; on a good one, it keeps the
        // extensions.
        read_optional(&file).ok().flatten().filter(|text| {
            serde_json::from_str::<serde_json::Value>(text).is_ok_and(|v| v.is_object())
        })
    } else {
        read_optional(&file).map_err(|err| format!("Cannot read config.json: {err}"))?
    };
    let text = match patch::apply_to_text(current.as_deref(), patches) {
        Ok(text) => text,
        Err(PatchError::Syntax { .. }) => return Err(SYNTAX_ERROR_TOAST.to_owned()),
        Err(err @ PatchError::NotObject) => return Err(format!("{err}; change not applied")),
    };
    write_config(&file, text.as_bytes())
}

/// Merges the snippets of an xlr8 or VS Code file into those of
/// `config.json`. Returns how many there were.
pub fn import_snippets(paths: &Paths, raw: &str, language: &str) -> Result<usize, String> {
    // Read now: the file may have changed while the dialog was open.
    let config: serde_json::Value = match read_optional(&paths.config_file()) {
        Ok(None) => serde_json::Value::Null,
        Ok(Some(text)) => serde_json::from_str(&text).map_err(|_| SYNTAX_ERROR_TOAST.to_owned())?,
        Err(err) => return Err(format!("Cannot read config.json: {err}")),
    };
    let saved = &config["code_editor"]["snippets"]["by_language"];
    let saved: Option<BTreeMap<String, Vec<UserSnippet>>> =
        serde_json::from_value(saved.clone())
            .map_err(|err| format!("The snippets of config.json are not valid: {err}"))?;
    let mut current: BTreeMap<String, Vec<UserSnippet>> = BTreeMap::new();
    for (lang, list) in saved.unwrap_or_default() {
        let lang = lang.trim().to_ascii_lowercase();
        current.entry(lang).or_default().extend(list);
    }
    let mut count = 0usize;
    for (lang, list) in snippets::import_snippets_json(raw, language)? {
        let bucket = current.entry(lang).or_default();
        for snip in list {
            bucket.retain(|s| s.prefix != snip.prefix);
            bucket.push(snip);
            count += 1;
        }
    }
    let value = serde_json::to_value(&current).map_err(|e| e.to_string())?;
    let path = patch::parse_path("code_editor.snippets.by_language");
    write_patches(paths, &[ConfigPatch::Set { path, value }])?;
    Ok(count)
}

fn save_config_text(paths: &Paths, text: &str) -> Result<(), String> {
    if let Err(err) = serde_json::from_str::<serde_json::Value>(text) {
        return Err(format!("config.json not saved: syntax error: {err}"));
    }
    write_config(&paths.config_file(), text.as_bytes())
}

fn write_config(file: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|err| format!("Cannot create {}: {err}", dir.display()))?;
    }
    write_atomic(file, bytes).map_err(|err| format!("Cannot write config.json: {err}"))
}

/// Copies `file` to `<file>.bak` when it exists.
fn backup(file: &Path) -> io::Result<()> {
    let mut bak = file.as_os_str().to_owned();
    bak.push(".bak");
    match std::fs::copy(file, PathBuf::from(bak)) {
        Ok(_) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

fn read_optional(file: &Path) -> io::Result<Option<String>> {
    match std::fs::read_to_string(file) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

/// Writes the whole theme (every key), 2-space indented.
fn write_theme(file: &Path, theme: &Theme) -> io::Result<()> {
    let mut text = serde_json::to_vec_pretty(theme).map_err(io::Error::other)?;
    text.push(b'\n');
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    write_atomic(file, &text)
}

/// Runs the reload parser on `text`: a syntax error, or one warning per
/// corrected field.
pub fn validate(text: &str) -> Vec<Diagnostic> {
    let mut warnings = Vec::new();
    match parse_config(text, &mut warnings) {
        Err(err) => vec![Diagnostic {
            line: err.line().saturating_sub(1),
            col: err.column().saturating_sub(1),
            severity: Severity::Error,
            message: err.to_string(),
        }],
        Ok(_) => warnings
            .into_iter()
            .map(|w| Diagnostic {
                // The line of its key (or of its nearest parent).
                line: crate::editor::json::path_line(text, &w.path),
                col: 0,
                severity: Severity::Warning,
                message: if w.path.is_empty() {
                    w.message
                } else {
                    format!("{}: {}", w.path, w.message)
                },
            })
            .collect(),
    }
}

/// Pending writes, with injected instants so the timing is testable.
#[derive(Default)]
struct Pending {
    patches: Vec<ConfigPatch>,
    /// When the oldest pending patch arrived.
    first_pending: Option<Instant>,
    last_write: Option<Instant>,
    themes: Vec<(PathBuf, Theme, Instant)>,
}

impl Pending {
    /// Queues `patch`, replacing a pending one for the same path (and
    /// dropping everything before a `ResetAll`).
    fn push_patch(&mut self, patch: ConfigPatch, now: Instant) {
        self.first_pending.get_or_insert(now);
        match &patch {
            ConfigPatch::ResetAll => self.patches.clear(),
            ConfigPatch::SetProfiles(_) => self
                .patches
                .retain(|p| !matches!(p, ConfigPatch::SetProfiles(_))),
            ConfigPatch::Set { path, .. } | ConfigPatch::Remove { path } => {
                self.patches.retain(|p| p.path() != Some(path.as_slice()))
            }
        }
        self.patches.push(patch);
    }

    fn push_theme(&mut self, file: PathBuf, theme: Theme, now: Instant) {
        self.themes.retain(|(f, _, _)| *f != file);
        self.themes.push((file, theme, now + THEME_DEBOUNCE));
    }

    /// When pending patches may be written.
    fn patch_due(&self) -> Option<Instant> {
        let first = self.first_pending.filter(|_| !self.patches.is_empty())?;
        Some(match self.last_write {
            Some(last) => first.max(last + PATCH_INTERVAL),
            // Nothing written yet: right away.
            None => first,
        })
    }

    /// Next instant something is due; `None` when idle.
    fn deadline(&self) -> Option<Instant> {
        let theme = self.themes.iter().map(|(_, _, due)| *due).min();
        match (self.patch_due(), theme) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn take_patches(&mut self, now: Instant) -> Option<Vec<ConfigPatch>> {
        if self.patch_due()? > now {
            return None;
        }
        self.first_pending = None;
        Some(std::mem::take(&mut self.patches))
    }

    fn wrote(&mut self, now: Instant) {
        self.last_write = Some(now);
    }

    fn take_themes(&mut self, now: Instant) -> Vec<(PathBuf, Theme)> {
        let (due, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.themes)
            .into_iter()
            .partition(|(_, _, at)| *at <= now);
        self.themes = waiting;
        due.into_iter().map(|(f, t, _)| (f, t)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::patch::parse_path;
    use crate::config::theme::Variant;
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn set(path: &str, value: serde_json::Value) -> ConfigPatch {
        ConfigPatch::Set {
            path: parse_path(path),
            value,
        }
    }

    fn temp_paths(tag: &str) -> Paths {
        let dir = std::env::temp_dir().join(format!(
            "xlr8-test-settings-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Paths {
            config_dir: dir.join("config"),
            data_dir: dir.join("data"),
        }
    }

    #[test]
    fn patches_for_the_same_path_coalesce() {
        let t0 = Instant::now();
        let mut p = Pending::default();
        p.push_patch(set("font.size", json!(14)), t0);
        p.push_patch(set("padding", json!(8)), t0);
        p.push_patch(set("font.size", json!(16)), t0);
        p.push_patch(
            ConfigPatch::Remove {
                path: parse_path("padding"),
            },
            t0,
        );
        let out = p.take_patches(t0).unwrap();
        assert_eq!(
            out,
            [
                set("font.size", json!(16)),
                ConfigPatch::Remove {
                    path: parse_path("padding")
                }
            ]
        );
        assert!(p.take_patches(t0).is_none());
    }

    #[test]
    fn reset_all_drops_earlier_patches() {
        let t0 = Instant::now();
        let mut p = Pending::default();
        p.push_patch(set("theme", json!("Nord")), t0);
        p.push_patch(ConfigPatch::ResetAll, t0);
        p.push_patch(set("padding", json!(8)), t0);
        assert_eq!(
            p.take_patches(t0).unwrap(),
            [ConfigPatch::ResetAll, set("padding", json!(8))]
        );
    }

    #[test]
    fn at_most_one_write_every_50_ms() {
        let t0 = Instant::now();
        let mut p = Pending::default();
        p.push_patch(set("font.size", json!(14)), t0);
        assert!(p.take_patches(t0).is_some(), "first write is immediate");
        p.wrote(t0);
        p.push_patch(set("font.size", json!(15)), t0 + ms(10));
        assert_eq!(p.deadline(), Some(t0 + PATCH_INTERVAL));
        assert!(p.take_patches(t0 + ms(49)).is_none());
        assert!(p.take_patches(t0 + ms(50)).is_some());
        assert_eq!(p.deadline(), None);
    }

    #[test]
    fn theme_writes_are_debounced_per_file() {
        let t0 = Instant::now();
        let mut p = Pending::default();
        let theme = Theme::base(Variant::Dark);
        p.push_theme("a.json".into(), theme.clone(), t0);
        p.push_theme("b.json".into(), theme.clone(), t0 + ms(100));
        p.push_theme("a.json".into(), theme.clone(), t0 + ms(200));
        assert_eq!(p.deadline(), Some(t0 + ms(400)));
        assert!(p.take_themes(t0 + ms(399)).is_empty());
        let due: Vec<_> = p
            .take_themes(t0 + ms(400))
            .into_iter()
            .map(|(f, _)| f)
            .collect();
        assert_eq!(due, [PathBuf::from("b.json")]);
        let due: Vec<_> = p
            .take_themes(t0 + ms(500))
            .into_iter()
            .map(|(f, _)| f)
            .collect();
        assert_eq!(due, [PathBuf::from("a.json")]);
        assert_eq!(p.deadline(), None);
    }

    #[test]
    fn validate_reports_syntax_errors_and_warnings() {
        let d = validate("{\n  \"theme\": \"Nord\",,\n}");
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].severity, Severity::Error);
        assert_eq!(d[0].line, 1, "0-based line of the error");

        let d = validate(
            "{
  \"font\": {
    \"size\": 500
  }
}",
        );
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].severity, Severity::Warning);
        assert!(d[0].message.starts_with("font.size"), "{d:?}");
        assert_eq!(d[0].line, 2, "the line of the `size` key");

        assert!(validate("{ \"version\": 1 }").is_empty());
    }

    #[test]
    fn write_patches_creates_missing_file_and_rejects_syntax_errors() {
        let paths = temp_paths("write");
        write_patches(&paths, &[set("theme", json!("Nord"))]).unwrap();
        let text = std::fs::read_to_string(paths.config_file()).unwrap();
        assert_eq!(text, "{\n  \"version\": 1,\n  \"theme\": \"Nord\"\n}\n");

        std::fs::write(paths.config_file(), "{ \"theme\": ,}").unwrap();
        let err = write_patches(&paths, &[set("padding", json!(8))]).unwrap_err();
        assert_eq!(err, SYNTAX_ERROR_TOAST);
        let text = std::fs::read_to_string(paths.config_file()).unwrap();
        assert_eq!(text, "{ \"theme\": ,}", "nothing written");

        // Reset works on a broken file and keeps it as .bak.
        write_patches(&paths, &[ConfigPatch::ResetAll]).unwrap();
        let text = std::fs::read_to_string(paths.config_file()).unwrap();
        assert_eq!(text, "{\n  \"version\": 1\n}\n");
        let bak = std::fs::read_to_string(paths.config_dir.join("config.json.bak")).unwrap();
        assert_eq!(bak, "{ \"theme\": ,}");
        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn migrate_resetting_the_file_keeps_the_extensions() {
        let paths = temp_paths("reset-extensions");
        let on = ["extensions", "api"].map(str::to_owned).to_vec();
        let patch = ConfigPatch::Set {
            path: on,
            value: json!(true),
        };
        write_patches(&paths, &[set("padding", json!(8)), patch]).unwrap();
        write_patches(&paths, &[ConfigPatch::ResetAll]).unwrap();
        let text = std::fs::read_to_string(paths.config_file()).unwrap();
        let config: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            config,
            json!({ "version": 1, "extensions": { "api": true } })
        );
        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    /// Any error reading `config.json` was taken for a missing file, and an
    /// almost empty one was written over it (SPEC 41).
    #[test]
    fn importing_snippets_never_loses_an_unreadable_config() {
        let paths = temp_paths("snippets");
        std::fs::create_dir_all(&paths.config_dir).unwrap();
        let snippets = r#"{ "Log": { "prefix": "clg", "body": "console.log($1)" } }"#;
        let import = || import_snippets(&paths, snippets, "javascript");
        // Not UTF-8: it exists, but it cannot be read as text.
        let broken = b"{ \"version\": 1, \"theme\": \"\xff\" }";
        std::fs::write(paths.config_file(), broken).unwrap();
        assert!(import().is_err());
        assert_eq!(std::fs::read(paths.config_file()).unwrap(), broken);
        // Not JSON.
        std::fs::write(paths.config_file(), "{ \"version\": 1,").unwrap();
        assert!(import().is_err());
        assert_eq!(
            std::fs::read_to_string(paths.config_file()).unwrap(),
            "{ \"version\": 1,"
        );
        // Missing: created. Valid: the rest of it stays.
        std::fs::remove_file(paths.config_file()).unwrap();
        assert_eq!(import(), Ok(1));
        std::fs::write(paths.config_file(), r#"{ "version": 1, "theme": "x" }"#).unwrap();
        assert_eq!(import(), Ok(1));
        let text = std::fs::read_to_string(paths.config_file()).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["theme"], json!("x"));
        let list = &value["code_editor"]["snippets"]["by_language"]["javascript"];
        assert_eq!(list[0]["prefix"], json!("clg"));
        // The ones the file has by now stay.
        let other = r#"{ "Loop": { "prefix": "fo", "body": "for" } }"#;
        assert_eq!(import_snippets(&paths, other, "javascript"), Ok(1));
        assert_eq!(import(), Ok(1));
        let text = std::fs::read_to_string(paths.config_file()).unwrap();
        assert!(text.contains("\"clg\"") && text.contains("\"fo\""));
        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn save_config_text_rejects_syntax_errors() {
        let paths = temp_paths("save");
        assert!(save_config_text(&paths, "{ nope").is_err());
        assert!(!paths.config_file().exists());
        save_config_text(&paths, "{ \"version\": 1 }\n").unwrap();
        assert_eq!(
            std::fs::read_to_string(paths.config_file()).unwrap(),
            "{ \"version\": 1 }\n"
        );
        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn rename_theme_moves_the_file_to_the_new_slug() {
        let paths = temp_paths("rename");
        let dir = paths.themes_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let from = dir.join("mine.json");
        std::fs::write(&from, "{ \"name\": \"Mine\" }").unwrap();
        let mut theme = Theme::base(Variant::Dark);
        theme.name = "Solar Flare".to_owned();
        rename_theme(&paths, &from, &theme).unwrap();
        assert!(!from.exists());
        let text = std::fs::read_to_string(dir.join("solar-flare.json")).unwrap();
        assert!(text.contains("\"name\": \"Solar Flare\""));
        assert!(
            text.contains("\"background\""),
            "the whole theme is written"
        );
        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    #[test]
    fn import_theme_renames_taken_names_and_rejects_invalid_files() {
        let paths = temp_paths("import-theme");
        let src = paths.config_dir.parent().unwrap().join("in.json");
        std::fs::write(
            &src,
            r##"{ "name": "xlr8 Dark", "background": "#000000" }"##,
        )
        .unwrap();
        assert_eq!(import_theme(&paths, &src).unwrap(), "xlr8 Dark (2)");
        assert_eq!(import_theme(&paths, &src).unwrap(), "xlr8 Dark (3)");
        let files = crate::config::theme::theme_files(&paths.themes_dir());
        assert_eq!(files.len(), 2, "{files:?}");

        std::fs::write(&src, "{ nope").unwrap();
        assert!(import_theme(&paths, &src).is_err());
        std::fs::write(&src, r#"{ "author": "x" }"#).unwrap();
        assert!(import_theme(&paths, &src).is_err());
        assert_eq!(
            crate::config::theme::theme_files(&paths.themes_dir()).len(),
            2,
            "nothing written"
        );
        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }

    /// End to end: a patch sent to the worker writes config.json and the
    /// SPEC 04 watcher turns it into `SettingsReloaded`.
    #[test]
    fn patch_reaches_the_watcher_as_settings_reloaded() {
        let paths = temp_paths("e2e");
        std::fs::create_dir_all(paths.themes_dir()).unwrap();
        std::fs::write(paths.config_file(), "{ \"version\": 1 }\n").unwrap();

        let (tx, rx) = mpsc::channel::<UserEvent>();
        let tx = Arc::new(Mutex::new(tx));
        let watch_tx = Arc::clone(&tx);
        let (ready_tx, ready_rx) = mpsc::channel();
        let _watcher = crate::config::watcher::spawn_with(
            paths.clone(),
            std::time::SystemTime::now(),
            move || {
                let _ = ready_tx.send(());
            },
            move |event| {
                watch_tx
                    .lock()
                    .map(|tx| tx.send(event).is_ok())
                    .unwrap_or(false)
            },
        )
        .expect("watcher starts");
        ready_rx.recv().expect("the watcher listens");

        let worker_tx = Arc::clone(&tx);
        let worker = SettingsWorker::spawn(paths.clone(), move |event| {
            worker_tx
                .lock()
                .map(|tx| tx.send(event).is_ok())
                .unwrap_or(false)
        })
        .expect("worker starts");
        worker.send(SettingsJob::Patch(set("font.size", json!(21.0))));

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut reloaded = None;
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            match rx.recv_timeout(left) {
                Ok(UserEvent::SettingsReloaded { settings, .. }) => {
                    if (settings.config.font.size - 21.0).abs() < f32::EPSILON {
                        reloaded = Some(settings);
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        assert!(reloaded.is_some(), "no SettingsReloaded with font.size 21");
        let text = std::fs::read_to_string(paths.config_file()).unwrap();
        assert_eq!(
            text,
            "{\n  \"version\": 1,\n  \"font\": {\n    \"size\": 21.0\n  }\n}\n"
        );
        drop(worker);
        let _ = std::fs::remove_dir_all(paths.config_dir.parent().unwrap());
    }
}
