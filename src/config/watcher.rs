//! Hot reload (SPEC 04): a `config-watch` thread watches the config
//! directory and `themes/` with `notify` (directories, not files: editors
//! that save by renaming replace the file). After the first relevant event it
//! waits for [`DEBOUNCE`] without new events, then reads and parses
//! everything on this thread and sends the resolved settings to the event
//! loop. The UI thread only compares and applies.

use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use winit::event_loop::EventLoopProxy;

use super::paths::Paths;
use super::schema::{CONFIG_SCHEMA_FILE, THEME_SCHEMA_FILE};
use crate::event::UserEvent;

/// Quiet time after the last event before reloading. One save produces
/// several events; 25 ms leaves ample room under the 100 ms target.
pub const DEBOUNCE: Duration = Duration::from_millis(25);

/// Starts the `config-watch` thread. `None` (logged) when the thread or the
/// watcher cannot start: xlr8 then runs without hot reload.
pub fn spawn(paths: Paths, proxy: EventLoopProxy<UserEvent>) -> Option<JoinHandle<()>> {
    spawn_with(paths, move |event| proxy.send_event(event).is_ok())
}

/// [`spawn`] with any event sink; `send` returns `false` once nobody listens
/// (tests use a channel instead of the event loop).
pub fn spawn_with(
    paths: Paths,
    send: impl Fn(UserEvent) -> bool + Send + 'static,
) -> Option<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("config-watch".to_owned())
        .spawn(move || {
            // Directory creation and OS watcher setup run off the main thread
            // so startup never blocks on disk I/O before the first frame.
            for dir in [paths.themes_dir(), paths.code_themes_dir()] {
                if let Err(err) = std::fs::create_dir_all(&dir) {
                    log::warn!(
                        "config: cannot create {}: {err}; hot reload is off",
                        dir.display()
                    );
                    return;
                }
            }
            let (tx, rx) = mpsc::channel();
            let mut watcher = match RecommendedWatcher::new(tx, notify::Config::default()) {
                Ok(watcher) => watcher,
                Err(err) => {
                    log::warn!("config: cannot start the file watcher: {err}; hot reload is off");
                    return;
                }
            };
            for dir in [
                paths.config_dir.clone(),
                paths.themes_dir(),
                paths.code_themes_dir(),
            ] {
                if let Err(err) = watcher.watch(&dir, RecursiveMode::NonRecursive) {
                    log::warn!(
                        "config: cannot watch {}: {err}; hot reload is off",
                        dir.display()
                    );
                    return;
                }
            }
            // The watcher lives as long as the thread.
            let _watcher = watcher;
            let mut debounce = Debounce::default();
            // What the pending burst touched.
            let (mut settings, mut code_themes) = (false, false);
            loop {
                let received = match debounce.deadline() {
                    None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                    Some(deadline) => {
                        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    }
                };
                match received {
                    Ok(Ok(event)) => {
                        let touches_settings = is_relevant(&event, &paths);
                        let touches_code_themes = is_code_theme_change(&event, &paths);
                        if touches_settings || touches_code_themes {
                            settings |= touches_settings;
                            code_themes |= touches_code_themes;
                            debounce.event(Instant::now());
                        }
                    }
                    Ok(Err(err)) => log::warn!("config: watcher error: {err}"),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                if let Some(changed_at) = debounce.poll(Instant::now()) {
                    // A failed send: the event loop is gone.
                    if std::mem::take(&mut settings) && !send(reload(&paths, changed_at)) {
                        break;
                    }
                    if std::mem::take(&mut code_themes) && !send(UserEvent::CodeThemesChanged) {
                        break;
                    }
                }
            }
        })
        .map_err(|err| log::warn!("config: cannot start the config-watch thread: {err}"))
        .ok()
}

/// Reads everything again: the settings, or the error that keeps the last
/// valid ones.
fn reload(paths: &Paths, changed_at: Instant) -> UserEvent {
    let started = Instant::now();
    let event = match super::load(paths) {
        Ok((settings, warnings)) => UserEvent::SettingsReloaded {
            settings: Box::new(settings),
            warnings,
            changed_at,
        },
        Err(err) => UserEvent::SettingsError(err.to_string()),
    };
    log::debug!("config: reloaded in {:?}", started.elapsed());
    event
}

/// Whether `event` touches `config.json` or a theme: temporary files,
/// backups and the schemas are ignored, and so are reads.
fn is_relevant(event: &notify::Event, paths: &Paths) -> bool {
    if matches!(event.kind, EventKind::Access(_)) {
        return false;
    }
    event.paths.iter().any(|path| is_settings_file(path, paths))
}

/// Whether `event` touches `code-themes/` or one of its themes.
fn is_code_theme_change(event: &notify::Event, paths: &Paths) -> bool {
    if matches!(event.kind, EventKind::Access(_)) {
        return false;
    }
    let dir = paths.code_themes_dir();
    event.paths.iter().any(|path| {
        *path == dir
            || (path.parent() == Some(dir.as_path())
                && path.extension().is_some_and(|ext| ext == "json"))
    })
}

fn is_settings_file(path: &Path, paths: &Paths) -> bool {
    if path == paths.themes_dir() {
        // themes/ itself created, removed or renamed.
        return true;
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if name.ends_with(".tmp")
        || name.ends_with(".bak")
        || name == CONFIG_SCHEMA_FILE
        || name == THEME_SCHEMA_FILE
    {
        return false;
    }
    let in_themes = path.parent() == Some(paths.themes_dir().as_path());
    if in_themes {
        return path.extension().is_some_and(|ext| ext == "json");
    }
    name == "config.json" && path.parent() != Some(paths.code_themes_dir().as_path())
}

/// Debounce with injected instants: a reload is due [`DEBOUNCE`] after the
/// last event of a burst.
#[derive(Debug, Default)]
struct Debounce {
    /// First event of the pending burst: the start of the reload latency.
    first: Option<Instant>,
    last: Option<Instant>,
}

impl Debounce {
    fn event(&mut self, now: Instant) {
        self.first.get_or_insert(now);
        self.last = Some(now);
    }

    /// When the pending burst is due; `None` when idle (wait forever).
    fn deadline(&self) -> Option<Instant> {
        self.last.map(|last| last + DEBOUNCE)
    }

    /// `Some(first event)` once the burst is quiet for [`DEBOUNCE`]; the
    /// burst is then cleared.
    fn poll(&mut self, now: Instant) -> Option<Instant> {
        if self.deadline()? > now {
            return None;
        }
        self.last = None;
        self.first.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{AccessKind, CreateKind, ModifyKind};
    use std::path::PathBuf;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn burst_of_five_events_in_20_ms_reloads_once() {
        let t0 = Instant::now();
        let mut d = Debounce::default();
        let mut reloads = Vec::new();
        for i in 0..5 {
            let now = t0 + ms(i * 5);
            d.event(now);
            if let Some(at) = d.poll(now) {
                reloads.push(at);
            }
        }
        // Quiet: polled along the way until well past the deadline.
        for step in 21..60 {
            if let Some(at) = d.poll(t0 + ms(step)) {
                reloads.push(at);
            }
        }
        assert_eq!(reloads, [t0], "one reload, timed from the first event");
        // The reload is due 25 ms after the last event (t0 + 20 ms).
        assert_eq!(d.deadline(), None);
    }

    #[test]
    fn reload_waits_for_quiet_time() {
        let t0 = Instant::now();
        let mut d = Debounce::default();
        d.event(t0);
        assert_eq!(d.poll(t0 + ms(24)), None);
        d.event(t0 + ms(24));
        assert_eq!(d.deadline(), Some(t0 + ms(49)));
        assert_eq!(d.poll(t0 + ms(48)), None);
        assert_eq!(d.poll(t0 + ms(49)), Some(t0));
        assert_eq!(d.poll(t0 + ms(100)), None, "idle after the reload");
    }

    #[test]
    fn separate_bursts_reload_separately() {
        let t0 = Instant::now();
        let mut d = Debounce::default();
        d.event(t0);
        assert_eq!(d.poll(t0 + ms(30)), Some(t0));
        d.event(t0 + ms(200));
        assert_eq!(d.poll(t0 + ms(230)), Some(t0 + ms(200)));
    }

    fn paths() -> Paths {
        Paths {
            config_dir: PathBuf::from("cfg"),
            data_dir: PathBuf::from("data"),
        }
    }

    fn event(kind: EventKind, path: PathBuf) -> notify::Event {
        notify::Event::new(kind).add_path(path)
    }

    #[test]
    fn only_settings_files_are_relevant() {
        let p = paths();
        let modify = EventKind::Modify(ModifyKind::Any);
        let relevant = |path: PathBuf| is_relevant(&event(modify, path), &p);
        assert!(relevant(p.config_file()));
        assert!(relevant(p.themes_dir().join("dracula.json")));
        assert!(relevant(p.themes_dir()));
        assert!(!relevant(p.config_dir.join("config.json.tmp")));
        assert!(!relevant(p.config_dir.join("config.json.bak")));
        assert!(!relevant(p.themes_dir().join("dracula.json.bak")));
        assert!(!relevant(p.config_dir.join(CONFIG_SCHEMA_FILE)));
        assert!(!relevant(p.config_dir.join(THEME_SCHEMA_FILE)));
        assert!(!relevant(p.themes_dir().join("notes.txt")));
        assert!(!relevant(p.config_dir.join("other.json")));
        // Reads never trigger a reload.
        let read = event(EventKind::Access(AccessKind::Any), p.config_file());
        assert!(!is_relevant(&read, &p));
        // Code themes reload on their own (SPEC 22).
        let code = |path: PathBuf| is_code_theme_change(&event(modify, path), &p);
        assert!(code(p.code_themes_dir()));
        assert!(code(p.code_themes_dir().join("mine.json")));
        assert!(!code(p.code_themes_dir().join("mine.json.bak")));
        assert!(!code(p.themes_dir().join("dracula.json")));
        assert!(!relevant(p.code_themes_dir().join("mine.json")));
        let created = event(EventKind::Create(CreateKind::File), p.config_file());
        assert!(is_relevant(&created, &p));
    }
}
